// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_ref::blend::{RefBlend, RefBlendFactor, RefBlendOperation};
use xenora_ref::depth::CompareFunction;
use xenora_ref::graphics::{
    RefAttachment, RefStencilFace, RefStencilOperation, RefTranslatedDraw, RefTranslatedDrawOutput,
};
use xenora_ref::indexed::RefIndices;
use xenora_texture::SamplerDesc;

use super::{
    BlendFactor, BlendOperation, BlendState, ColorWriteMask, DepthCompare, IndexBuffer, MetalError,
    NativeCompute, TranslatedColorAttachment, TranslatedConstantBuffer, TranslatedDepthAttachment,
    TranslatedIndexedPass, TranslatedIndexedScene, TranslatedLoad, TranslatedStencilAttachment,
    TranslatedStencilFace, TranslatedStencilOperation,
};
use crate::sampler::MetalSampler;
use crate::texture_pipeline::{MetalRgba8Texture, Rgba8MipLevel, Rgba8TextureDesc};

impl NativeCompute {
    /// Adapt a shared translated-draw input to the native Metal backend. The
    /// supplied MSL and compiler metadata must describe its RDNA2 shader pair;
    /// the draw's original shader bytes are for the CPU reference backend.
    /// All returned attachment values come from native GPU readback.
    ///
    /// # Errors
    /// Invalid draw state or bindings, shader compilation, texture upload, or
    /// native Metal execution and readback failure.
    pub fn render_translated_draw(
        &self,
        source: &str,
        entries: [&str; 2],
        draw: &RefTranslatedDraw<'_>,
        vertex_constant_buffer_bytes: [usize; 4],
        fragment_constant_buffer_bytes: [usize; 4],
        writes_depth: bool,
    ) -> Result<RefTranslatedDrawOutput, MetalError> {
        if !(1..=4).contains(&draw.colors.len())
            || draw.vertex_constant_buffers.len() > 4
            || draw.pixel_constant_buffers.len() > 4
        {
            return Err(MetalError::new(
                "translated draw",
                "attachment or constant buffer count out of bounds",
            ));
        }
        let texture = draw
            .texture
            .map(|(bytes, width, height)| {
                let desc = Rgba8TextureDesc::new(width, height, 1)?;
                let texture = MetalRgba8Texture::upload(
                    self.device(),
                    desc,
                    &[Rgba8MipLevel::new_packed(0, width, height, bytes)],
                )?;
                let sampler = MetalSampler::new(self.device(), SamplerDesc::nearest_clamp())?;
                Ok::<_, MetalError>((texture, sampler))
            })
            .transpose()?;
        let vertex_constants: Vec<_> = draw
            .vertex_constant_buffers
            .iter()
            .map(|binding| TranslatedConstantBuffer {
                slot: binding.slot,
                bytes: binding.bytes,
            })
            .collect();
        let fragment_constants: Vec<_> = draw
            .pixel_constant_buffers
            .iter()
            .map(|binding| TranslatedConstantBuffer {
                slot: binding.slot,
                bytes: binding.bytes,
            })
            .collect();
        let scene = TranslatedIndexedScene {
            source,
            entries,
            extent: draw.extent,
            clear_color: [0; 4],
            positions: draw.positions,
            attributes: draw.attributes,
            indices: match draw.indices {
                RefIndices::U16(indices) => IndexBuffer::U16(indices),
                RefIndices::U32(indices) => IndexBuffer::U32(indices),
            },
            start_index: draw.start_index,
            index_count: draw.index_count,
            base_vertex: draw.base_vertex,
            texture: texture
                .as_ref()
                .map(|(texture, sampler)| (texture, sampler)),
            vertex_constants: &vertex_constants,
            fragment_constants: &fragment_constants,
            depth: None,
        };
        let colors: Vec<_> = draw
            .colors
            .iter()
            .map(|color| {
                let [red, green, blue, alpha] = color.mask;
                TranslatedColorAttachment {
                    load: match color.initial {
                        RefAttachment::Clear(value) => TranslatedLoad::Clear(value),
                        RefAttachment::Load(values) => TranslatedLoad::Load(values.as_flattened()),
                    },
                    blend: color.blend.map(blend),
                    write_mask: ColorWriteMask {
                        red,
                        green,
                        blue,
                        alpha,
                    },
                }
            })
            .collect();
        let output = self.render_translated_indexed_pass(&TranslatedIndexedPass {
            scene: &scene,
            colors: &colors,
            depth: draw.depth.map(|depth| TranslatedDepthAttachment {
                load: load(depth.initial),
                compare: compare(depth.compare),
                write: depth.write,
            }),
            stencil: draw.stencil.map(|stencil| TranslatedStencilAttachment {
                load: load(stencil.initial),
                front: stencil_face(stencil.front),
                back: stencil_face(stencil.back),
                reference: stencil.reference,
                read_mask: stencil.read_mask,
                write_mask: stencil.write_mask,
            }),
            scissor: draw
                .scissor
                .map(|scissor| [scissor.left, scissor.top, scissor.right, scissor.bottom]),
            front_counter_clockwise: draw.front_counter_clockwise,
            vertex_constant_buffer_bytes,
            fragment_constant_buffer_bytes,
            writes_depth,
        })?;
        let colors = output
            .colors
            .into_iter()
            .map(|bytes| {
                let (pixels, remainder) = bytes.as_chunks::<4>();
                if !remainder.is_empty() {
                    return Err(MetalError::new(
                        "translated draw",
                        "unaligned RGBA8 readback",
                    ));
                }
                Ok(pixels.to_vec())
            })
            .collect::<Result<_, MetalError>>()?;
        Ok(RefTranslatedDrawOutput {
            colors,
            depth: output.depth,
            stencil: output.stencil,
        })
    }
}

fn load<T: Copy>(initial: RefAttachment<'_, T>) -> TranslatedLoad<'_, T, T> {
    match initial {
        RefAttachment::Clear(value) => TranslatedLoad::Clear(value),
        RefAttachment::Load(values) => TranslatedLoad::Load(values),
    }
}

fn compare(value: CompareFunction) -> DepthCompare {
    match value {
        CompareFunction::Never => DepthCompare::Never,
        CompareFunction::Less => DepthCompare::Less,
        CompareFunction::Equal => DepthCompare::Equal,
        CompareFunction::LessEqual => DepthCompare::LessEqual,
        CompareFunction::Greater => DepthCompare::Greater,
        CompareFunction::NotEqual => DepthCompare::NotEqual,
        CompareFunction::GreaterEqual => DepthCompare::GreaterEqual,
        CompareFunction::Always => DepthCompare::Always,
    }
}

fn blend(value: RefBlend) -> BlendState {
    BlendState {
        source_rgb: blend_factor(value.source_rgb),
        destination_rgb: blend_factor(value.destination_rgb),
        rgb_operation: blend_operation(value.rgb_operation),
        source_alpha: blend_factor(value.source_alpha),
        destination_alpha: blend_factor(value.destination_alpha),
        alpha_operation: blend_operation(value.alpha_operation),
    }
}

fn blend_factor(value: RefBlendFactor) -> BlendFactor {
    match value {
        RefBlendFactor::Zero => BlendFactor::Zero,
        RefBlendFactor::One => BlendFactor::One,
        RefBlendFactor::SourceColor => BlendFactor::SourceColor,
        RefBlendFactor::OneMinusSourceColor => BlendFactor::OneMinusSourceColor,
        RefBlendFactor::SourceAlpha => BlendFactor::SourceAlpha,
        RefBlendFactor::OneMinusSourceAlpha => BlendFactor::OneMinusSourceAlpha,
        RefBlendFactor::DestinationColor => BlendFactor::DestinationColor,
        RefBlendFactor::OneMinusDestinationColor => BlendFactor::OneMinusDestinationColor,
        RefBlendFactor::DestinationAlpha => BlendFactor::DestinationAlpha,
        RefBlendFactor::OneMinusDestinationAlpha => BlendFactor::OneMinusDestinationAlpha,
    }
}

fn blend_operation(value: RefBlendOperation) -> BlendOperation {
    match value {
        RefBlendOperation::Add => BlendOperation::Add,
        RefBlendOperation::Subtract => BlendOperation::Subtract,
        RefBlendOperation::ReverseSubtract => BlendOperation::ReverseSubtract,
        RefBlendOperation::Min => BlendOperation::Min,
        RefBlendOperation::Max => BlendOperation::Max,
    }
}

fn stencil_face(face: RefStencilFace) -> TranslatedStencilFace {
    TranslatedStencilFace {
        compare: compare(face.compare),
        fail: stencil_operation(face.fail),
        depth_fail: stencil_operation(face.depth_fail),
        pass: stencil_operation(face.pass),
    }
}

fn stencil_operation(value: RefStencilOperation) -> TranslatedStencilOperation {
    match value {
        RefStencilOperation::Keep => TranslatedStencilOperation::Keep,
        RefStencilOperation::Zero => TranslatedStencilOperation::Zero,
        RefStencilOperation::Replace => TranslatedStencilOperation::Replace,
        RefStencilOperation::IncrementClamp => TranslatedStencilOperation::IncrementClamp,
        RefStencilOperation::DecrementClamp => TranslatedStencilOperation::DecrementClamp,
        RefStencilOperation::Invert => TranslatedStencilOperation::Invert,
        RefStencilOperation::IncrementWrap => TranslatedStencilOperation::IncrementWrap,
        RefStencilOperation::DecrementWrap => TranslatedStencilOperation::DecrementWrap,
    }
}
