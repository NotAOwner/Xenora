// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded native execution of trusted Metal object/mesh/fragment pipelines.

use std::ptr::NonNull;

use objc2::rc::autoreleasepool;
use objc2_foundation::NSRange;
use objc2_metal::{
    MTLClearColor, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLDevice, MTLGPUFamily,
    MTLIndirectCommandBuffer, MTLIndirectCommandBufferDescriptor, MTLIndirectCommandType,
    MTLIndirectRenderCommand, MTLLoadAction, MTLMeshRenderPipelineDescriptor, MTLPixelFormat,
    MTLRegion, MTLRenderCommandEncoder, MTLRenderPassDescriptor, MTLResourceOptions, MTLSize,
    MTLStorageMode, MTLStoreAction, MTLTexture, MTLTextureDescriptor, MTLTextureUsage, MTLViewport,
};

use super::render::verify_render_validation;
use crate::cache_key::{AttachmentKey, BindingLayout, PipelineKey, ShaderIdentity, Specialization};

use super::{
    MetalError, NativeCompute, compile_options, complete_command, find_function, validate_source,
};

const MAX_MESH_PIXELS: usize = 4096;
const MAX_MESH_THREADGROUPS: u32 = 64;
const MAX_MESH_THREADS: u32 = 128;
const MESH_PIXEL_FORMAT: MTLPixelFormat = MTLPixelFormat::RGBA8Unorm;

fn dimensions(dimensions: [u32; 3]) -> MTLSize {
    MTLSize {
        width: dimensions[0] as usize,
        height: dimensions[1] as usize,
        depth: dimensions[2] as usize,
    }
}

fn checked_threads(name: &'static str, dimensions: [u32; 3]) -> Result<u32, MetalError> {
    let product = dimensions
        .iter()
        .try_fold(1u32, |product, dimension| product.checked_mul(*dimension))
        .ok_or_else(|| MetalError::new(name, "threadgroup dimension overflow"))?;
    if product == 0 || product > MAX_MESH_THREADS {
        return Err(MetalError::new(
            name,
            format!("expected 1..={MAX_MESH_THREADS} threads per threadgroup"),
        ));
    }
    Ok(product)
}

fn checked_grid(dimensions: [u32; 3]) -> Result<(), MetalError> {
    let product = dimensions
        .iter()
        .try_fold(1u32, |product, dimension| product.checked_mul(*dimension))
        .ok_or_else(|| MetalError::new("mesh grid bounds", "grid dimension overflow"))?;
    if product == 0 || product > MAX_MESH_THREADGROUPS {
        return Err(MetalError::new(
            "mesh grid bounds",
            format!("expected 1..={MAX_MESH_THREADGROUPS} object threadgroups"),
        ));
    }
    Ok(())
}

fn mesh_pipeline_key(
    source: &str,
    entries: [&str; 3],
    object_thread_count: u32,
    mesh_thread_count: u32,
    payload_bytes: usize,
    indirect: bool,
) -> PipelineKey {
    let empty = BindingLayout::empty();
    let auxiliary = u64::from(object_thread_count)
        | u64::from(mesh_thread_count) << 8
        | ((payload_bytes / 4) as u64) << 16
        | u64::from(indirect) << 32;
    PipelineKey::mesh(
        (ShaderIdentity::new(source, entries[0]), empty),
        (ShaderIdentity::new(source, entries[1]), empty),
        (ShaderIdentity::new(source, entries[2]), empty),
        Specialization::current(crate::archive::current_shader_validation()),
        AttachmentKey {
            color_formats: [1, 0, 0, 0],
            color_count: 1,
            depth_format: 0,
            sample_count: 1,
            blend: 0,
        },
        auxiliary,
    )
}

/// Bounded object/mesh/fragment draw description for the witness ABI.
pub struct MeshDraw<'a> {
    pub source: &'a str,
    /// Object, mesh and fragment entry point names.
    pub entries: [&'a str; 3],
    pub object_threadgroups: [u32; 3],
    pub object_threads: [u32; 3],
    pub mesh_threads: [u32; 3],
    pub payload_bytes: usize,
    pub extent: [usize; 2],
    pub clear: [u8; 4],
    /// Execute the mesh draw through a one-command `MTLIndirectCommandBuffer`.
    pub indirect: bool,
}

fn indirect_command_buffer(
    buffer: &objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn MTLIndirectCommandBuffer>>,
) -> &objc2::runtime::ProtocolObject<dyn MTLIndirectCommandBuffer> {
    buffer
}

impl NativeCompute {
    /// Whether this device supports mesh draws inside indirect command buffers.
    #[must_use]
    pub fn supports_mesh_indirect_commands(&self) -> bool {
        self.device.supportsFamily(MTLGPUFamily::Apple9)
    }

    /// Render one bounded object+mesh+fragment pipeline into an RGBA8 target.
    ///
    /// `entries` are object, mesh and fragment entry points. The grid passed
    /// to Metal is the object grid; the object shader itself chooses the mesh
    /// grid through `mesh_grid_properties`. No host-created geometry buffers
    /// are part of this witness ABI.
    pub fn render_mesh_rgba8(&self, draw: MeshDraw<'_>) -> Result<Vec<u8>, MetalError> {
        let MeshDraw {
            source,
            entries,
            object_threadgroups,
            object_threads,
            mesh_threads,
            payload_bytes,
            extent: [width, height],
            clear,
            indirect,
        } = draw;
        let pixels = width
            .checked_mul(height)
            .filter(|&count| (1..=MAX_MESH_PIXELS).contains(&count))
            .ok_or_else(|| MetalError::new("mesh render bounds", "expected 1..=4096 pixels"))?;
        if payload_bytes == 0 || payload_bytes > 16 * 1024 || !payload_bytes.is_multiple_of(4) {
            return Err(MetalError::new(
                "mesh payload bounds",
                "expected a nonzero multiple of four up to 16 KiB",
            ));
        }
        validate_source(source, &entries)?;
        if indirect && !self.supports_mesh_indirect_commands() {
            return Err(MetalError::new(
                MetalError::MESH_INDIRECT_UNAVAILABLE,
                "mesh draws in indirect command buffers require Apple GPU family 9",
            ));
        }
        checked_grid(object_threadgroups)?;
        let object_thread_count = checked_threads("object threadgroup bounds", object_threads)?;
        let mesh_thread_count = checked_threads("mesh threadgroup bounds", mesh_threads)?;
        let key = mesh_pipeline_key(
            source,
            entries,
            object_thread_count,
            mesh_thread_count,
            payload_bytes,
            indirect,
        );

        autoreleasepool(|_| {
            let options = compile_options()?;
            let library = self.compile_library(source, &options)?;
            let object = find_function(&library, entries[0])?;
            let mesh = find_function(&library, entries[1])?;
            let fragment = find_function(&library, entries[2])?;

            let descriptor = MTLMeshRenderPipelineDescriptor::new();
            // SAFETY: The three functions come from one validated library and
            // have the object/mesh/fragment signatures generated by xenora-dxil.
            unsafe {
                descriptor.setObjectFunction(Some(&object));
                descriptor.setMeshFunction(Some(&mesh));
                descriptor.setFragmentFunction(Some(&fragment));
                descriptor.setRasterSampleCount(1);
                descriptor.setSupportIndirectCommandBuffers(indirect);
            }
            descriptor.setMaxTotalThreadsPerObjectThreadgroup(object_thread_count as usize);
            descriptor.setMaxTotalThreadsPerMeshThreadgroup(mesh_thread_count as usize);
            descriptor.setPayloadMemoryLength(payload_bytes);
            // SAFETY: slot zero is in range for the fixed color attachment array.
            unsafe { descriptor.colorAttachments().objectAtIndexedSubscript(0) }
                .setPixelFormat(MESH_PIXEL_FORMAT);
            let pipeline = self.cached_render_pipeline(key, source, &entries, || {
                let mut archive_guard = self
                    .binary_archive
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let pipeline = if let Some(archive) = archive_guard.as_mut() {
                    if archive.shader_validation() != crate::archive::current_shader_validation() {
                        return Err(MetalError::new(
                            "render_mesh_rgba8",
                            "attached binary archive validation mode does not match MTL_SHADER_VALIDATION",
                        ));
                    }
                    let pipeline = archive.compile_mesh_pipeline(&self.device, &descriptor)?;
                    archive.add_mesh_pipeline(&descriptor)?;
                    pipeline
                } else {
                    self.device
                        .newRenderPipelineStateWithMeshDescriptor_options_reflection_error(
                            &descriptor,
                            objc2_metal::MTLPipelineOption::None,
                            None,
                        )
                        .map_err(|error| {
                            MetalError::new(
                                "newRenderPipelineStateWithMeshDescriptor",
                                error.localizedDescription().to_string(),
                            )
                        })?
                };
                verify_render_validation(&pipeline)?;
                Ok(pipeline)
            })?;

            // SAFETY: RGBA8Unorm is renderable on Apple family 7+, whose
            // presence is checked when NativeCompute opens the device.
            let texture_descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MESH_PIXEL_FORMAT,
                    width,
                    height,
                    false,
                )
            };
            texture_descriptor.setStorageMode(MTLStorageMode::Shared);
            texture_descriptor.setUsage(MTLTextureUsage::RenderTarget);
            let texture = self
                .device
                .newTextureWithDescriptor(&texture_descriptor)
                .ok_or_else(|| {
                    MetalError::new(
                        "newTextureWithDescriptor",
                        "mesh render target allocation failed",
                    )
                })?;
            let pass = MTLRenderPassDescriptor::renderPassDescriptor();
            let [red, green, blue, alpha] = clear.map(|value| f64::from(value) / 255.0);
            // SAFETY: slot zero is in range for the fixed color attachment array.
            let attachment = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
            attachment.setTexture(Some(&texture));
            attachment.setLoadAction(MTLLoadAction::Clear);
            attachment.setClearColor(MTLClearColor {
                red,
                green,
                blue,
                alpha,
            });
            attachment.setStoreAction(MTLStoreAction::Store);

            let indirect_buffer = indirect
                .then(|| {
                    let descriptor = MTLIndirectCommandBufferDescriptor::new();
                    descriptor.setCommandTypes(MTLIndirectCommandType::DrawMeshThreadgroups);
                    descriptor.setInheritPipelineState(false);
                    descriptor.setMaxVertexBufferBindCount(0);
                    descriptor.setMaxFragmentBufferBindCount(0);
                    // SAFETY: This witness binds no object or mesh stage buffers.
                    unsafe {
                        descriptor.setMaxObjectBufferBindCount(0);
                        descriptor.setMaxMeshBufferBindCount(0);
                    }
                    // SAFETY: One command is a valid bounded maximum for the
                    // newly created descriptor; allocation failure is checked.
                    let buffer = unsafe {
                        self.device
                            .newIndirectCommandBufferWithDescriptor_maxCommandCount_options(
                                &descriptor,
                                1,
                                MTLResourceOptions::empty(),
                            )
                    }
                    .ok_or_else(|| {
                        MetalError::new(
                            "newIndirectCommandBufferWithDescriptor",
                            "mesh indirect command buffer allocation failed",
                        )
                    })?;
                    // SAFETY: zero is inside the one-command allocation.
                    let indirect_command = unsafe { buffer.indirectRenderCommandAtIndex(0) };
                    indirect_command.setRenderPipelineState(&pipeline);
                    indirect_command
                        .drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                            dimensions(object_threadgroups),
                            dimensions(object_threads),
                            dimensions(mesh_threads),
                        );
                    Ok::<_, MetalError>(buffer)
                })
                .transpose()?;

            let command = self
                .queue
                .commandBuffer()
                .ok_or_else(|| MetalError::new("commandBuffer", "mesh command buffer failed"))?;
            let encoder = command
                .renderCommandEncoderWithDescriptor(&pass)
                .ok_or_else(|| {
                    MetalError::new(
                        "renderCommandEncoderWithDescriptor",
                        "mesh render encoder creation failed",
                    )
                })?;
            encoder.setRenderPipelineState(&pipeline);
            encoder.setViewport(MTLViewport {
                originX: 0.0,
                originY: 0.0,
                width: width as f64,
                height: height as f64,
                znear: 0.0,
                zfar: 1.0,
            });
            if let Some(indirect_buffer) = &indirect_buffer {
                // SAFETY: The buffer contains one live mesh command and remains
                // retained by this scope until command completion below.
                unsafe {
                    encoder.executeCommandsInBuffer_withRange(
                        indirect_command_buffer(indirect_buffer),
                        NSRange::new(0, 1),
                    );
                }
            } else {
                encoder.drawMeshThreadgroups_threadsPerObjectThreadgroup_threadsPerMeshThreadgroup(
                    dimensions(object_threadgroups),
                    dimensions(object_threads),
                    dimensions(mesh_threads),
                );
            }
            encoder.endEncoding();
            complete_command(&command)?;

            let mut output = vec![0u8; pixels * 4];
            let region = MTLRegion {
                origin: objc2_metal::MTLOrigin { x: 0, y: 0, z: 0 },
                size: MTLSize {
                    width,
                    height,
                    depth: 1,
                },
            };
            // SAFETY: GPU writes have completed and the initialized output
            // allocation exactly covers the tightly packed shared texture.
            unsafe {
                texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                    NonNull::from(output.as_mut_slice()).cast(),
                    width * 4,
                    region,
                    0,
                );
            }
            Ok(output)
        })
    }
}
