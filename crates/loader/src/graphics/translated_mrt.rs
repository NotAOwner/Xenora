// SPDX-License-Identifier: GPL-3.0-or-later

//! State of the bounded synthetic translated graphics pipeline.

use super::{GraphicsError, GraphicsHandle};
use std::sync::Arc;
use xenora_ref::depth::CompareFunction;
use xenora_ref::graphics::{
    RefStencilFace, RefStencilOperation, RefTranslatedDraw, RefTranslatedDrawOutput,
};

#[path = "translated_mrt_config.rs"]
mod config;

pub(crate) use config::decode_stencil_reference;
pub use config::{
    TranslatedColorState, TranslatedConstantBinding, TranslatedPipelineConfig,
    TranslatedStencilState,
};

/// A compiled translated draw and its stage-specific resource requirements.
pub struct TranslatedPass<'a> {
    pub msl: &'a str,
    pub draw: RefTranslatedDraw<'a>,
    pub vertex_constant_buffer_bytes: [usize; 4],
    pub fragment_constant_buffer_bytes: [usize; 4],
    pub writes_depth: bool,
}

pub(super) type SharedTranslatedPassBackend = Arc<
    dyn Fn(&TranslatedPass<'_>) -> Result<RefTranslatedDrawOutput, GraphicsError> + Send + Sync,
>;

/// A render target receives either its existing contents or a clear color.
#[derive(Clone, Copy, Debug)]
pub struct TranslatedColorBinding {
    pub target: GraphicsHandle,
    pub clear: Option<[u8; 4]>,
}

#[derive(Clone, Copy, Debug)]
pub struct TranslatedDepthBinding {
    pub target: GraphicsHandle,
    pub clear_depth: Option<f32>,
    pub clear_stencil: Option<u8>,
}

use super::{
    Descriptor, GraphicsBackendId, GraphicsCommand, GraphicsContext, GraphicsPipelineState,
    GraphicsResource, IndexFormat, READ_STATES, ResourceDimension, ResourceStates, SamplerDesc,
    TableBindings, TextureFormat, TextureView, TranslatedDraw,
};
use crate::memory::GuestMemory;
use xenora_ref::graphics::{
    RefAttachment, RefColorTarget, RefConstantBuffer, RefDepthTarget, RefScissor, RefStencilTarget,
    render_translated_draw,
};
use xenora_ref::indexed::RefIndices;

#[derive(Clone, Debug)]
pub enum TranslatedCommand {
    RenderTargets(Vec<TranslatedColorBinding>),
    DepthStencil(Option<TranslatedDepthBinding>),
    StencilReference(u8),
    ConstantBuffer {
        stage: usize,
        slot: usize,
        binding: TranslatedConstantBinding,
    },
}

impl TranslatedCommand {
    pub(super) fn references(&self, resource: GraphicsHandle) -> bool {
        match self {
            Self::RenderTargets(bindings) => {
                bindings.iter().any(|binding| binding.target == resource)
            }
            Self::DepthStencil(Some(binding)) => binding.target == resource,
            _ => false,
        }
    }
}

#[derive(Default)]
pub(super) struct TranslatedBindings {
    pub colors: Option<Vec<TranslatedColorBinding>>,
    pub depth: Option<TranslatedDepthBinding>,
    pub stencil_reference: u8,
    pub constants: [[Option<TranslatedConstantBinding>; 4]; 2],
}

impl TranslatedBindings {
    pub fn apply(&mut self, command: &TranslatedCommand) {
        match command {
            TranslatedCommand::RenderTargets(targets) => self.colors = Some(targets.clone()),
            TranslatedCommand::DepthStencil(binding) => self.depth = *binding,
            TranslatedCommand::StencilReference(reference) => self.stencil_reference = *reference,
            TranslatedCommand::ConstantBuffer {
                stage,
                slot,
                binding,
            } => self.constants[*stage][*slot] = Some(*binding),
        }
    }

    pub fn finish_draw(&mut self) {
        if let Some(colors) = &mut self.colors {
            for color in colors {
                color.clear = None;
            }
        }
        if let Some(depth) = &mut self.depth {
            depth.clear_depth = None;
            depth.clear_stencil = None;
        }
    }
}

impl GraphicsContext {
    /// Create a combined D32_FLOAT depth plane and an eight-bit stencil plane.
    /// Readback is tightly packed depth words followed by stencil bytes.
    pub fn create_translated_depth_stencil(
        &mut self,
        device: GraphicsHandle,
        width: u32,
        height: u32,
    ) -> Result<GraphicsHandle, GraphicsError> {
        let handle = self.create_depth_stencil(device, width, height)?;
        self.resources
            .get_mut(&handle)
            .expect("created depth resource")
            .data
            .resize(width as usize * height as usize * 5, 0);
        Ok(handle)
    }

    pub fn set_metal_translated_pass_backend<F>(&mut self, renderer: F)
    where
        F: Fn(&TranslatedPass<'_>) -> Result<RefTranslatedDrawOutput, GraphicsError>
            + Send
            + Sync
            + 'static,
    {
        self.translated_pass_backend = Some(Arc::new(renderer));
        self.backend_id = GraphicsBackendId::MetalNative;
    }

    pub fn create_translated_pipeline_state(
        &mut self,
        device: GraphicsHandle,
        root_signature: GraphicsHandle,
        vertex_shader: &[u8],
        pixel_shader: &[u8],
        config: TranslatedPipelineConfig,
    ) -> Result<GraphicsHandle, GraphicsError> {
        // Ordinary creation performs device ownership and shader validation.
        let handle = self.create_graphics_pipeline_state(
            device,
            root_signature,
            vertex_shader,
            pixel_shader,
        )?;
        let pipeline = self.pipelines.get_mut(&handle).expect("created pipeline");
        if pipeline.compiled.graphics_color_count != config.colors.len() {
            self.pipelines.remove(&handle);
            return Err(GraphicsError::InvalidDescriptor);
        }
        pipeline.translated_config = Some(config);
        Ok(handle)
    }

    fn record_translated_command(
        &mut self,
        list: GraphicsHandle,
        command: TranslatedCommand,
    ) -> Result<(), GraphicsError> {
        let list = self
            .command_lists
            .get_mut(&list)
            .ok_or(GraphicsError::InvalidCommandListHandle)?;
        if !list.is_recording {
            return Err(GraphicsError::CommandListNotRecording);
        }
        list.commands.push(GraphicsCommand::Translated(command));
        Ok(())
    }

    pub fn cmd_set_translated_render_targets(
        &mut self,
        list: GraphicsHandle,
        bindings: &[TranslatedColorBinding],
    ) -> Result<(), GraphicsError> {
        if !(1..=4).contains(&bindings.len()) {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let bindings: Vec<_> = bindings
            .iter()
            .map(|binding| TranslatedColorBinding {
                target: self.resolve_dxgi_buffer_handle(binding.target),
                clear: binding.clear,
            })
            .collect();
        let device = self
            .command_lists
            .get(&list)
            .ok_or(GraphicsError::InvalidCommandListHandle)?
            .device;
        for (index, binding) in bindings.iter().enumerate() {
            let resource = self
                .resources
                .get(&binding.target)
                .ok_or(GraphicsError::InvalidResourceHandle)?;
            if resource.device != device
                || resource.texture_format != Some(TextureFormat::Rgba8Unorm)
                || bindings[..index]
                    .iter()
                    .any(|prior| prior.target == binding.target)
            {
                return Err(GraphicsError::InvalidDescriptor);
            }
        }
        self.record_translated_command(list, TranslatedCommand::RenderTargets(bindings))
    }

    pub fn cmd_set_translated_depth_stencil(
        &mut self,
        list: GraphicsHandle,
        binding: Option<TranslatedDepthBinding>,
    ) -> Result<(), GraphicsError> {
        if let Some(binding) = binding {
            let device = self
                .command_lists
                .get(&list)
                .ok_or(GraphicsError::InvalidCommandListHandle)?
                .device;
            let resource = self
                .resources
                .get(&binding.target)
                .ok_or(GraphicsError::InvalidResourceHandle)?;
            if resource.device != device
                || !resource.depth_stencil
                || binding
                    .clear_depth
                    .is_some_and(|depth| !(0.0..=1.0).contains(&depth))
                || (binding.clear_stencil.is_some() && !has_stencil_plane(resource))
            {
                return Err(GraphicsError::InvalidDescriptor);
            }
        }
        self.record_translated_command(list, TranslatedCommand::DepthStencil(binding))
    }

    pub fn cmd_set_translated_stencil_reference(
        &mut self,
        list: GraphicsHandle,
        reference: u8,
    ) -> Result<(), GraphicsError> {
        self.record_translated_command(list, TranslatedCommand::StencilReference(reference))
    }

    pub fn cmd_set_translated_constant_buffer(
        &mut self,
        list: GraphicsHandle,
        stage: usize,
        slot: usize,
        binding: TranslatedConstantBinding,
    ) -> Result<(), GraphicsError> {
        if stage > 1 || slot > 3 {
            return Err(GraphicsError::InvalidDescriptor);
        }
        self.record_translated_command(
            list,
            TranslatedCommand::ConstantBuffer {
                stage,
                slot,
                binding: binding.validate()?,
            },
        )
    }
}

pub(super) fn has_stencil_plane(resource: &GraphicsResource) -> bool {
    resource.depth_stencil
        && resource.data.len() == resource.desc.width as usize * resource.desc.height as usize * 5
}

fn valid_color_target(
    resource: &GraphicsResource,
    device: GraphicsHandle,
    extent: [usize; 2],
) -> bool {
    resource.device == device
        && resource.state == ResourceStates::RENDER_TARGET
        && resource.texture_format == Some(TextureFormat::Rgba8Unorm)
        && resource.desc.width == extent[0] as u64
        && resource.desc.height == extent[1] as u32
        && resource.data.len() == extent[0] * extent[1] * 4
}

pub(super) struct TranslatedDrawParams<'a> {
    pub pipeline: GraphicsHandle,
    pub vertex: (GraphicsHandle, usize, usize),
    pub index: (GraphicsHandle, usize, IndexFormat),
    pub start_index: usize,
    pub index_count: usize,
    pub base_vertex: i32,
    pub extent: [usize; 2],
    pub colors: &'a [TranslatedColorBinding],
    pub depth: Option<TranslatedDepthBinding>,
    pub legacy_depth_test: bool,
    pub legacy_depth_write: bool,
    pub scissor: Option<(i32, i32, i32, i32)>,
    pub bindings: &'a TableBindings,
    pub translated: &'a TranslatedBindings,
    pub device: GraphicsHandle,
    pub backend: GraphicsBackendId,
    pub legacy_native_single_draw: bool,
}

fn read_constants(
    memory: &GuestMemory,
    required: [usize; 4],
    bound: &[Option<TranslatedConstantBinding>; 4],
    legacy_address: Option<u64>,
) -> Result<[Option<Vec<u8>>; 4], GraphicsError> {
    let mut result = [const { None }; 4];
    for (slot, required) in required.into_iter().enumerate() {
        if required == 0 {
            continue;
        }
        let len = required.div_ceil(256) * 256;
        let binding = bound[slot]
            .or_else(|| {
                (slot == 0)
                    .then_some(legacy_address)
                    .flatten()
                    .map(|address| TranslatedConstantBinding {
                        address,
                        byte_length: len,
                    })
            })
            .ok_or(GraphicsError::InvalidDescriptor)?
            .validate()?;
        if binding.byte_length < len {
            return Err(GraphicsError::InvalidDescriptor);
        }
        // Validate the complete guest-declared view and pass exactly the padded
        // shader footprint to the reference/native backends.
        let mut bytes = vec![0; binding.byte_length];
        memory.read_bytes(binding.address, &mut bytes)?;
        bytes.truncate(len);
        result[slot] = Some(bytes);
    }
    Ok(result)
}

// A legacy callback can accept a loaded plane only when every pixel equals
// one clear value. A nonuniform plane requires the extended backend.
fn uniform_initial_value<T: Copy + PartialEq>(
    initial: RefAttachment<'_, T>,
) -> Result<T, GraphicsError> {
    match initial {
        RefAttachment::Clear(value) => Ok(value),
        RefAttachment::Load(values) => values
            .first()
            .copied()
            .filter(|first| values.iter().all(|value| value == first))
            .ok_or(GraphicsError::Unsupported(
                "legacy native callback cannot load a nonuniform attachment",
            )),
    }
}

fn constant_views(storage: &[Option<Vec<u8>>; 4]) -> Vec<RefConstantBuffer<'_>> {
    storage
        .iter()
        .enumerate()
        .filter_map(|(slot, bytes)| {
            Some(RefConstantBuffer {
                slot: slot as u8,
                bytes: bytes.as_deref()?,
            })
        })
        .collect()
}

impl GraphicsContext {
    /// Validate and execute a translated indexed draw without changing its
    /// resources until every target and backend readback has been checked.
    pub(super) fn render_translated_pass(
        &self,
        memory: &GuestMemory,
        params: &TranslatedDrawParams<'_>,
    ) -> Result<RefTranslatedDrawOutput, GraphicsError> {
        let pipeline = self
            .pipelines
            .get(&params.pipeline)
            .ok_or(GraphicsError::InvalidDescriptor)?;
        let (signature_handle, signature) = params
            .bindings
            .root_signature
            .as_ref()
            .ok_or(GraphicsError::InvalidDescriptor)?;
        if pipeline.device != params.device
            || *signature_handle != pipeline.root_signature
            || pipeline.compiled.graphics_color_count != params.colors.len()
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let [width, height] = params.extent;
        if width == 0 || height == 0 || width > 512 || height > 512 {
            return Err(GraphicsError::InvalidViewport);
        }
        let legacy;
        let config = if let Some(config) = &pipeline.translated_config {
            config
        } else {
            legacy = TranslatedPipelineConfig {
                colors: vec![
                    TranslatedColorState {
                        blend: None,
                        mask: [true; 4]
                    };
                    params.colors.len()
                ],
                depth_compare: if params.legacy_depth_test {
                    CompareFunction::Less
                } else {
                    CompareFunction::Always
                },
                depth_write: params.legacy_depth_write,
                stencil: None,
                front_counter_clockwise: false,
            };
            &legacy
        };
        let mut color_data = Vec::with_capacity(params.colors.len());
        for (index, binding) in params.colors.iter().enumerate() {
            let resource = self
                .resources
                .get(&binding.target)
                .ok_or(GraphicsError::InvalidResourceHandle)?;
            if !valid_color_target(resource, params.device, params.extent)
                || params.colors[..index]
                    .iter()
                    .any(|prior| prior.target == binding.target)
            {
                return Err(GraphicsError::InvalidDescriptor);
            }
            color_data.push(resource.data.as_chunks::<4>().0);
        }
        let targets: Vec<_> = params
            .colors
            .iter()
            .zip(&config.colors)
            .zip(color_data)
            .map(|((binding, state), data)| RefColorTarget {
                initial: binding
                    .clear
                    .map_or(RefAttachment::Load(data), RefAttachment::Clear),
                blend: state.blend,
                mask: state.mask,
            })
            .collect();
        let mut depth_store = Vec::new();
        let mut depth = None;
        let mut stencil = None;
        if let Some(binding) = params.depth {
            let resource = self
                .resources
                .get(&binding.target)
                .ok_or(GraphicsError::InvalidResourceHandle)?;
            let pixels = width * height;
            if resource.device != params.device
                || !resource.depth_stencil
                || resource.state != ResourceStates::DEPTH_WRITE
                || resource.desc.width != width as u64
                || resource.desc.height != height as u32
                || resource.data.len() < pixels * 4
                || (config.stencil.is_some() && !has_stencil_plane(resource))
            {
                return Err(GraphicsError::InvalidDescriptor);
            }
            depth_store.extend(
                resource.data[..pixels * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|depth| f32::from_le_bytes(*depth)),
            );
            depth = Some(RefDepthTarget {
                initial: binding
                    .clear_depth
                    .map_or(RefAttachment::Load(&depth_store), RefAttachment::Clear),
                compare: config.depth_compare,
                write: config.depth_write,
            });
            if has_stencil_plane(resource) {
                // An inactive stencil test still binds the plane with neutral
                // operations, so loads and clears are executed by the backend.
                let neutral_face = RefStencilFace {
                    compare: CompareFunction::Always,
                    fail: RefStencilOperation::Keep,
                    depth_fail: RefStencilOperation::Keep,
                    pass: RefStencilOperation::Keep,
                };
                let state = config.stencil.unwrap_or(TranslatedStencilState {
                    read_mask: 0,
                    write_mask: 0,
                    front: neutral_face,
                    back: neutral_face,
                });
                stencil = Some(RefStencilTarget {
                    initial: binding.clear_stencil.map_or(
                        RefAttachment::Load(&resource.data[pixels * 4..]),
                        RefAttachment::Clear,
                    ),
                    reference: params.translated.stencil_reference,
                    read_mask: state.read_mask,
                    write_mask: state.write_mask,
                    front: state.front,
                    back: state.back,
                });
            }
        } else if pipeline.compiled.graphics_writes_depth
            || config.stencil.is_some()
            || (pipeline.translated_config.is_some()
                && (config.depth_write || config.depth_compare != CompareFunction::Always))
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let scissor = params
            .scissor
            .map(|(left, top, right, bottom)| {
                if left < 0
                    || top < 0
                    || right < left
                    || bottom < top
                    || right as usize > width
                    || bottom as usize > height
                {
                    return Err(GraphicsError::InvalidScissorRect);
                }
                Ok(RefScissor {
                    left: left as usize,
                    top: top as usize,
                    right: right as usize,
                    bottom: bottom as usize,
                })
            })
            .transpose()?;
        let legacy_address = signature
            .cbv_parameter
            .and_then(|parameter| params.bindings.root_cbvs[parameter]);
        let vertex_constants = read_constants(
            memory,
            pipeline.compiled.graphics_vertex_constant_buffer_bytes,
            &params.translated.constants[0],
            legacy_address,
        )?;
        let pixel_constants = read_constants(
            memory,
            pipeline.compiled.graphics_fragment_constant_buffer_bytes,
            &params.translated.constants[1],
            // Preserve the old PSO's shared root b0 contract; the extended
            // PSO requires an independent fragment binding.
            legacy_address.filter(|_| pipeline.translated_config.is_none()),
        )?;
        let vertex_constants = constant_views(&vertex_constants);
        let pixel_constants = constant_views(&pixel_constants);
        let texture = self.translated_sampled_texture(memory, params, pipeline)?;
        let geometry = self.translated_geometry(memory, params)?;
        let draw = RefTranslatedDraw {
            vertex_shader: &pipeline.vertex_shader,
            pixel_shader: &pipeline.pixel_shader,
            extent: params.extent,
            positions: &geometry.positions,
            attributes: &geometry.attributes,
            indices: geometry.indices.as_ref(),
            start_index: params.start_index,
            index_count: params.index_count,
            base_vertex: params.base_vertex,
            texture: texture
                .as_ref()
                .map(|texture| (texture.bytes.as_slice(), texture.width, texture.height)),
            vertex_constant_buffers: &vertex_constants,
            pixel_constant_buffers: &pixel_constants,
            colors: &targets,
            depth,
            stencil,
            scissor,
            front_counter_clockwise: config.front_counter_clockwise,
        };
        let output = if params.backend == GraphicsBackendId::MetalNative {
            if let Some(backend) = &self.translated_pass_backend {
                backend(&TranslatedPass {
                    msl: &pipeline.compiled.msl,
                    draw,
                    vertex_constant_buffer_bytes: pipeline
                        .compiled
                        .graphics_vertex_constant_buffer_bytes,
                    fragment_constant_buffer_bytes: pipeline
                        .compiled
                        .graphics_fragment_constant_buffer_bytes,
                    writes_depth: pipeline.compiled.graphics_writes_depth,
                })?
            } else {
                // The original Rust callback has no attachment-load, stencil,
                // scissor, or independent stage binding contract. Keep its
                // single-draw ABI, with the same resource validation as the
                // extended renderer.
                let backend = self
                    .translated_backend
                    .as_ref()
                    .ok_or(GraphicsError::NativeMetalRequired)?;
                if !params.legacy_native_single_draw
                    || params.translated.colors.is_some()
                    || params.translated.depth.is_some()
                    || pipeline.translated_config.is_some()
                    || params
                        .translated
                        .constants
                        .iter()
                        .flatten()
                        .any(Option::is_some)
                    || targets.len() != 1
                    || scissor.is_some()
                    || stencil.is_some()
                    || pipeline.compiled.graphics_constant_buffer_bytes[1..]
                        .iter()
                        .any(|bytes| *bytes != 0)
                {
                    return Err(GraphicsError::Unsupported(
                        "legacy native translated callback requires a single cleared color/depth draw",
                    ));
                }
                let clear_color = uniform_initial_value(targets[0].initial)?;
                let legacy_depth = depth
                    .map(|target| {
                        Ok::<_, GraphicsError>((
                            uniform_initial_value(target.initial)?,
                            params.legacy_depth_test,
                            params.legacy_depth_write,
                        ))
                    })
                    .transpose()?;
                let constant_buffer = vertex_constants
                    .iter()
                    .chain(&pixel_constants)
                    .map(|binding| binding.bytes)
                    .max_by_key(|bytes| bytes.len());
                let (indices16, indices32) = match &geometry.indices {
                    OwnedIndices::U16(indices) => (Some(indices.as_slice()), None),
                    OwnedIndices::U32(indices) => (None, Some(indices.as_slice())),
                };
                let output = backend(&TranslatedDraw {
                    msl: &pipeline.compiled.msl,
                    extent: params.extent,
                    clear_color,
                    positions: &geometry.positions,
                    attributes: &geometry.attributes,
                    indices16,
                    indices32,
                    start_index: params.start_index,
                    index_count: params.index_count,
                    base_vertex: params.base_vertex,
                    texture: texture.as_ref().map(|texture| TextureView {
                        format: TextureFormat::Rgba8Unorm,
                        width: texture.width as u32,
                        height: texture.height as u32,
                        bytes: &texture.bytes,
                    }),
                    constant_buffer,
                    depth: legacy_depth,
                })?;
                if output.color.len() != width * height * 4 {
                    return Err(GraphicsError::BackendError(
                        "legacy translated color readback has the wrong extent".into(),
                    ));
                }
                RefTranslatedDrawOutput {
                    colors: vec![output.color.as_chunks::<4>().0.to_vec()],
                    depth: output.depth,
                    stencil: None,
                }
            }
        } else {
            render_translated_draw(&draw)
                .map_err(|error| GraphicsError::BackendError(error.to_string()))?
        };
        let pixels = width * height;
        if output.colors.len() != targets.len()
            || output.colors.iter().any(|target| target.len() != pixels)
            || output.depth.as_ref().map(Vec::len) != depth.map(|_| pixels)
            || output.stencil.as_ref().map(Vec::len) != stencil.map(|_| pixels)
            || output
                .depth
                .as_ref()
                .is_some_and(|depth| depth.iter().any(|value| !(0.0..=1.0).contains(value)))
        {
            return Err(GraphicsError::BackendError(
                "translated attachment readback has the wrong extent".into(),
            ));
        }
        Ok(output)
    }

    pub(super) fn commit_translated_pass(
        resources: &mut std::collections::HashMap<GraphicsHandle, GraphicsResource>,
        params: &TranslatedDrawParams<'_>,
        output: &RefTranslatedDrawOutput,
    ) {
        for (target, pixels) in params.colors.iter().zip(&output.colors) {
            let resource = resources
                .get_mut(&target.target)
                .expect("validated color target");
            resource.data.as_chunks_mut::<4>().0.copy_from_slice(pixels);
        }
        if let Some(binding) = params.depth {
            let resource = resources
                .get_mut(&binding.target)
                .expect("validated depth target");
            if let Some(depth) = &output.depth {
                for (bytes, value) in resource.data[..depth.len() * 4]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(depth)
                {
                    *bytes = value.to_le_bytes();
                }
            }
            if let Some(stencil) = &output.stencil {
                let offset = params.extent[0] * params.extent[1] * 4;
                resource.data[offset..].copy_from_slice(stencil);
            }
        }
    }

    fn translated_sampled_texture(
        &self,
        memory: &GuestMemory,
        params: &TranslatedDrawParams<'_>,
        pipeline: &GraphicsPipelineState,
    ) -> Result<Option<SampledTexture>, GraphicsError> {
        if !pipeline.compiled.graphics_uses_texture {
            return Ok(None);
        }
        let (_, signature) = params
            .bindings
            .root_signature
            .as_ref()
            .ok_or(GraphicsError::InvalidDescriptor)?;
        let srv = self.resolve_table(params.bindings, signature.srv, params.bindings.srv_heap)?;
        let sampler = self.resolve_table(
            params.bindings,
            signature.sampler,
            params.bindings.sampler_heap,
        )?;
        let (
            Descriptor::Srv {
                resource: handle,
                format: TextureFormat::Rgba8Unorm,
                level: 0,
            },
            Descriptor::Sampler(sampler),
        ) = (srv, sampler)
        else {
            return Err(GraphicsError::InvalidDescriptor);
        };
        if sampler != SamplerDesc::point_clamp()
            || params.colors.iter().any(|binding| binding.target == handle)
            || params.depth.is_some_and(|binding| binding.target == handle)
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let resource = self
            .resources
            .get(&handle)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if resource.device != params.device
            || resource.depth_stencil
            || resource.texture_format != Some(TextureFormat::Rgba8Unorm)
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let state = resource.state.0;
        // COMMON promotes to a shader-resource read; explicit read states
        // may combine PIXEL_SHADER_RESOURCE with other read-only states.
        if state != ResourceStates::COMMON.0
            && (state & ResourceStates::PIXEL_SHADER_RESOURCE.0 == 0 || state & !READ_STATES != 0)
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        let width = resource.desc.width as usize;
        let height = resource.desc.height as usize;
        let mut bytes = vec![0; width * height * 4];
        Self::read_resource(resource, memory, 0, &mut bytes)?;
        Ok(Some(SampledTexture {
            width,
            height,
            bytes,
        }))
    }
}

struct SampledTexture {
    width: usize,
    height: usize,
    bytes: Vec<u8>,
}
struct TranslatedGeometry {
    positions: Vec<[f32; 4]>,
    attributes: Vec<[f32; 4]>,
    indices: OwnedIndices,
}
enum OwnedIndices {
    U16(Vec<u16>),
    U32(Vec<u32>),
}
impl OwnedIndices {
    fn as_ref(&self) -> RefIndices<'_> {
        match self {
            Self::U16(indices) => RefIndices::U16(indices),
            Self::U32(indices) => RefIndices::U32(indices),
        }
    }
}

impl GraphicsContext {
    fn translated_geometry(
        &self,
        memory: &GuestMemory,
        params: &TranslatedDrawParams<'_>,
    ) -> Result<TranslatedGeometry, GraphicsError> {
        let (vertex_handle, vertex_offset, vertex_stride) = params.vertex;
        let (index_handle, index_offset, format) = params.index;
        let vertex = self
            .resources
            .get(&vertex_handle)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        let index = self
            .resources
            .get(&index_handle)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if vertex.device != params.device
            || index.device != params.device
            || vertex.desc.dimension != ResourceDimension::Buffer
            || index.desc.dimension != ResourceDimension::Buffer
            || vertex_stride < 32
            || params.index_count == 0
            || !params.index_count.is_multiple_of(3)
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let valid_read_state = |state: ResourceStates, allowed: u32| {
            state == ResourceStates::COMMON
                || (state.0 & allowed != 0 && state.0 & !READ_STATES == 0)
        };
        // XenoraCreateBuffer historically creates both vertex and index
        // buffers in VERTEX_AND_CONSTANT_BUFFER. Admit that synthetic index
        // state as well as INDEX_BUFFER, but reject exclusive write states.
        if !valid_read_state(vertex.state, ResourceStates::VERTEX_AND_CONSTANT_BUFFER.0)
            || !valid_read_state(
                index.state,
                ResourceStates::INDEX_BUFFER.0 | ResourceStates::VERTEX_AND_CONSTANT_BUFFER.0,
            )
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        let end = params
            .start_index
            .checked_add(params.index_count)
            .filter(|end| *end <= 4096)
            .ok_or(GraphicsError::IndexOutOfRange)?;
        let mut indices = vec![0u32; end];
        let mut max_vertex = 0;
        for (at, value) in indices.iter_mut().enumerate().skip(params.start_index) {
            let offset = index_offset
                .checked_add(at * format.size())
                .ok_or(GraphicsError::IndexOutOfRange)?;
            *value = match format {
                IndexFormat::R16Uint => {
                    let mut bytes = [0; 2];
                    Self::read_resource(index, memory, offset, &mut bytes)?;
                    u32::from(u16::from_le_bytes(bytes))
                }
                IndexFormat::R32Uint => {
                    let mut bytes = [0; 4];
                    Self::read_resource(index, memory, offset, &mut bytes)?;
                    u32::from_le_bytes(bytes)
                }
            };
            let restart = match format {
                IndexFormat::R16Uint => u32::from(u16::MAX),
                IndexFormat::R32Uint => u32::MAX,
            };
            let addressed = i64::from(*value) + i64::from(params.base_vertex);
            if *value == restart || !(0..1024).contains(&addressed) {
                return Err(GraphicsError::IndexOutOfRange);
            }
            max_vertex = max_vertex.max(addressed as usize);
        }
        let mut positions = Vec::with_capacity(max_vertex + 1);
        let mut attributes = Vec::with_capacity(max_vertex + 1);
        for at in 0..=max_vertex {
            let offset = at
                .checked_mul(vertex_stride)
                .and_then(|offset| offset.checked_add(vertex_offset))
                .ok_or(GraphicsError::IndexOutOfRange)?;
            let mut bytes = [0; 32];
            Self::read_resource(vertex, memory, offset, &mut bytes)?;
            let mut record = [[0.0f32; 4]; 2];
            for (value, bytes) in record
                .as_flattened_mut()
                .iter_mut()
                .zip(bytes.as_chunks::<4>().0)
            {
                *value = f32::from_le_bytes(*bytes);
                if !value.is_finite() {
                    return Err(GraphicsError::InvalidDescriptor);
                }
            }
            positions.push(record[0]);
            attributes.push(record[1]);
        }
        let indices = match format {
            IndexFormat::R16Uint => {
                OwnedIndices::U16(indices.into_iter().map(|value| value as u16).collect())
            }
            IndexFormat::R32Uint => OwnedIndices::U32(indices),
        };
        Ok(TranslatedGeometry {
            positions,
            attributes,
            indices,
        })
    }
}
