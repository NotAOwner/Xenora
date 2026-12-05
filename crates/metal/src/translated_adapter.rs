// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_ref::blend::{RefBlend, RefBlendFactor, RefBlendOperation};
use xenora_ref::depth::CompareFunction;
use xenora_ref::graphics::{
    RefAttachment, RefGraphicsSampler, RefGraphicsTexture, RefGraphicsTextureFormat,
    RefStencilFace, RefStencilOperation, RefTranslatedDraw, RefTranslatedDrawOutput,
};
use xenora_ref::indexed::RefIndices;
use xenora_texture::{
    AddressMode, BcCopyAlignment, BcFormat, BcTextureDesc, BcTextureLayout, BorderColor,
    FilterMode, PackedBcUpload, SamplerDesc, decode_bc1,
};

use super::{
    BlendFactor, BlendOperation, BlendState, ColorWriteMask, DepthCompare, IndexBuffer, MetalError,
    NativeCompute, TranslatedColorAttachment, TranslatedConstantBuffer, TranslatedDepthAttachment,
    TranslatedIndexedPass, TranslatedIndexedScene, TranslatedLoad, TranslatedSampledTexture,
    TranslatedStencilAttachment, TranslatedStencilFace, TranslatedStencilOperation,
};
use crate::sampler::MetalSampler;
use crate::texture_detile::MetalBcTexture;
use crate::texture_pipeline::{MetalRgba8Texture, Rgba8MipLevel, Rgba8TextureDesc};

enum UploadedTexture {
    Rgba8(MetalRgba8Texture),
    Bc1(MetalBcTexture),
}

impl UploadedTexture {
    fn raw(&self) -> &objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture> {
        match self {
            Self::Rgba8(texture) => texture.raw(),
            Self::Bc1(texture) => texture.raw(),
        }
    }
}

fn sampler_desc(raw: RefGraphicsSampler) -> Result<SamplerDesc, MetalError> {
    let invalid = || {
        MetalError::new(
            "translated sampler",
            "unsupported filter, address mode, border color or LOD",
        )
    };
    if raw.filter & !0x15 != 0 || !(-16.0..=15.99).contains(&raw.mip_lod_bias) {
        return Err(invalid());
    }
    let filter = |bit| {
        if raw.filter & bit == 0 {
            FilterMode::Nearest
        } else {
            FilterMode::Linear
        }
    };
    let address = |mode| match mode {
        1 => Ok(AddressMode::Wrap),
        2 => Ok(AddressMode::Mirror),
        3 => Ok(AddressMode::ClampToEdge),
        4 => Ok(AddressMode::ClampToBorder),
        5 => Ok(AddressMode::MirrorOnce),
        _ => Err(invalid()),
    };
    let border_color = match raw.border_color {
        [0.0, 0.0, 0.0, 0.0] => BorderColor::TransparentBlack,
        [0.0, 0.0, 0.0, 1.0] => BorderColor::OpaqueBlack,
        [1.0, 1.0, 1.0, 1.0] => BorderColor::OpaqueWhite,
        _ if raw.address_u != 4 && raw.address_v != 4 => BorderColor::TransparentBlack,
        _ => return Err(invalid()),
    };
    Ok(SamplerDesc {
        min_filter: filter(0x10),
        mag_filter: filter(0x4),
        mip_filter: filter(0x1),
        address_u: address(raw.address_u)?,
        address_v: address(raw.address_v)?,
        min_lod: raw.min_lod,
        max_lod: raw.max_lod,
        explicit_mip: None,
        border_color,
    })
}

fn invalid_texture() -> MetalError {
    MetalError::new(
        "translated sampled texture",
        "invalid mip chain length or dimensions",
    )
}

fn upload_rgba8(
    gpu: &NativeCompute,
    desc: Rgba8TextureDesc,
    mut bytes: &[u8],
) -> Result<UploadedTexture, MetalError> {
    let mut levels = Vec::new();
    for level in 0..desc.mips {
        let (width, height) = desc.mip_extent(level)?;
        let size = width * height * 4;
        let (level_bytes, rest) = bytes.split_at_checked(size).ok_or_else(invalid_texture)?;
        bytes = rest;
        levels.push(Rgba8MipLevel::new_packed(level, width, height, level_bytes));
    }
    if !bytes.is_empty() {
        return Err(invalid_texture());
    }
    Ok(UploadedTexture::Rgba8(MetalRgba8Texture::upload(
        gpu.device(),
        desc,
        &levels,
    )?))
}

/// Native BC1 interpolation may round the palette differently from the
/// canonical integer BC1 decoder. Only selectors that read exact channel
/// extremes or transparent black are admitted to the compressed path.
fn exact_bc1_block(block: [u8; 8], width: usize, height: usize) -> bool {
    let endpoints = [
        u16::from_le_bytes([block[0], block[1]]),
        u16::from_le_bytes([block[2], block[3]]),
    ];
    let exact_endpoint = |word| {
        [0xf800, 0x07e0, 0x001f].into_iter().all(|mask| {
            let channel = word & mask;
            channel == 0 || channel == mask
        })
    };
    (0..height).all(|y| {
        (0..width).all(|x| match (block[4 + y] >> (2 * x)) & 3 {
            selector @ 0..=1 => exact_endpoint(endpoints[usize::from(selector)]),
            3 => endpoints[0] <= endpoints[1],
            _ => false,
        })
    })
}

/// Return a canonical RGBA8 mip chain if any selected BC1 texel needs
/// deterministic palette expansion. Otherwise the original compressed chain
/// can be uploaded directly. Every logical mip extent is preserved.
fn canonical_bc1(desc: Rgba8TextureDesc, bytes: &[u8]) -> Result<Option<Vec<u8>>, MetalError> {
    let layout = BcTextureLayout::new(
        BcTextureDesc {
            width: desc.width,
            height: desc.height,
            mips: desc.mips,
            layers: 1,
            format: BcFormat::Bc1,
        },
        BcCopyAlignment::TIGHT,
    )
    .map_err(|_| invalid_texture())?;
    let upload = PackedBcUpload::new(&layout, bytes).map_err(|_| invalid_texture())?;
    let levels = (0..desc.mips)
        .map(|level| upload.subresource(0, level).map_err(|_| invalid_texture()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut exact = true;
    for level in &levels {
        for block_y in 0..level.height.div_ceil(4) {
            for block_x in 0..level.width.div_ceil(4) {
                let offset = block_y * level.row_pitch + block_x * 8;
                let block = level.bytes[offset..offset + 8].try_into().unwrap();
                let width = (level.width - block_x * 4).min(4);
                let height = (level.height - block_y * 4).min(4);
                exact &= exact_bc1_block(block, width, height);
            }
        }
    }
    if exact {
        return Ok(None);
    }

    let mut rgba = Vec::new();
    for level in levels {
        let start = rgba.len();
        rgba.resize(start + level.width * level.height * 4, 0);
        for block_y in 0..level.height.div_ceil(4) {
            for block_x in 0..level.width.div_ceil(4) {
                let offset = block_y * level.row_pitch + block_x * 8;
                let decoded = decode_bc1(level.bytes[offset..offset + 8].try_into().unwrap());
                let width = (level.width - block_x * 4).min(4);
                let height = (level.height - block_y * 4).min(4);
                for y in 0..height {
                    let destination = start + ((block_y * 4 + y) * level.width + block_x * 4) * 4;
                    rgba[destination..destination + width * 4]
                        .copy_from_slice(decoded[y * 4..y * 4 + width].as_flattened());
                }
            }
        }
    }
    Ok(Some(rgba))
}

fn upload_texture(
    gpu: &NativeCompute,
    view: &RefGraphicsTexture<'_>,
) -> Result<UploadedTexture, MetalError> {
    if !(1..=8).contains(&view.mips) || view.width > 1920 || view.height > 1920 {
        return Err(invalid_texture());
    }
    let desc = Rgba8TextureDesc::new(view.width, view.height, view.mips)?;
    match view.format {
        RefGraphicsTextureFormat::Rgba8Unorm => upload_rgba8(gpu, desc, view.bytes),
        RefGraphicsTextureFormat::Bc1Unorm => {
            if let Some(rgba) = canonical_bc1(desc, view.bytes)? {
                upload_rgba8(gpu, desc, &rgba)
            } else {
                Ok(UploadedTexture::Bc1(MetalBcTexture::upload_bc1(
                    gpu.device(),
                    view.width,
                    view.height,
                    view.mips,
                    view.bytes,
                )?))
            }
        }
    }
}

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
            || draw.sampled_textures.len() > 4
        {
            return Err(MetalError::new(
                "translated draw",
                "attachment or constant buffer count out of bounds",
            ));
        }
        let mut slots = [false; 4];
        slots[0] = draw.texture.is_some();
        for view in draw.sampled_textures {
            let slot = usize::from(view.slot);
            if slot >= slots.len() || slots[slot] {
                return Err(MetalError::new(
                    "translated draw",
                    "invalid or duplicate sampled texture slot",
                ));
            }
            slots[slot] = true;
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
        let sampled = draw
            .sampled_textures
            .iter()
            .map(|view| {
                let texture = upload_texture(self, view)?;
                let sampler = MetalSampler::new(self.device(), sampler_desc(view.sampler)?)?;
                Ok::<_, MetalError>((texture, sampler))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sampled_textures: Vec<_> = draw
            .sampled_textures
            .iter()
            .zip(&sampled)
            .map(|(view, (texture, sampler))| TranslatedSampledTexture {
                slot: view.slot,
                texture: texture.raw(),
                sampler,
                lod_bias: view.sampler.mip_lod_bias,
            })
            .collect();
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
            instance_count: draw.instance_count,
            start_instance_location: draw.start_instance_location,
            instances: draw.instances,
            sampled_textures: &sampled_textures,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d3d_filter_bits_map_to_independent_native_filters() {
        for (bit, filters) in [
            (
                0x10,
                [FilterMode::Linear, FilterMode::Nearest, FilterMode::Nearest],
            ),
            (
                0x4,
                [FilterMode::Nearest, FilterMode::Linear, FilterMode::Nearest],
            ),
            (
                0x1,
                [FilterMode::Nearest, FilterMode::Nearest, FilterMode::Linear],
            ),
        ] {
            let desc = sampler_desc(RefGraphicsSampler {
                filter: bit,
                ..RefGraphicsSampler::point_clamp()
            })
            .unwrap();
            assert_eq!([desc.min_filter, desc.mag_filter, desc.mip_filter], filters);
        }
    }

    #[test]
    fn compressed_bc1_is_used_only_for_exact_visible_selectors() {
        let desc = Rgba8TextureDesc::new(1, 1, 1).unwrap();
        // The only visible texel selects red. All unused storage selectors
        // read an inexact interpolated entry, which cannot affect this view.
        let mut block = [0x00, 0xf8, 0x1f, 0x00, 0xfc, 0xff, 0xff, 0xff];
        assert!(canonical_bc1(desc, &block).unwrap().is_none());
        block[4] = 0xfe;
        assert_eq!(
            canonical_bc1(desc, &block).unwrap().unwrap(),
            [170, 0, 85, 255]
        );

        // Non-extreme RGB565 components are expanded canonically even when
        // their selectors read endpoint zero directly.
        let block = [0x00, 0x08, 0x00, 0x00, 0, 0, 0, 0];
        assert_eq!(
            canonical_bc1(desc, &block).unwrap().unwrap(),
            [8, 0, 0, 255]
        );

        // Transparent black in the three-color palette is exact even with
        // a non-extreme endpoint, provided no visible texel reads it.
        let block = [0x00, 0x00, 0x00, 0x08, 0xff, 0xff, 0xff, 0xff];
        assert!(canonical_bc1(desc, &block).unwrap().is_none());
    }

    #[test]
    fn canonical_bc1_expands_each_logical_mip_without_edge_padding() {
        let desc = Rgba8TextureDesc::new(5, 3, 3).unwrap();
        let bytes = [
            0x00, 0xf8, 0, 0, 0, 0, 0, 0, 0x1f, 0, 0, 0, 0, 0, 0, 0, 0x00, 0xf8, 0x1f, 0, 0xee,
            0xee, 0xee, 0xee, 0x00, 0x00, 0x00, 0x08, 0xff, 0xff, 0xff, 0xff,
        ];
        let mut row = [255, 0, 0, 255].repeat(4);
        row.extend([0, 0, 255, 255]);
        let mut expected = row.repeat(3);
        expected.extend([170, 0, 85, 255, 85, 0, 170, 255]);
        expected.extend([0; 4]);
        assert_eq!(canonical_bc1(desc, &bytes).unwrap().unwrap(), expected);
        assert!(canonical_bc1(desc, &bytes[..31]).is_err());
    }

    #[test]
    fn unsupported_native_sampler_parameters_fail() {
        for raw in [
            RefGraphicsSampler {
                filter: 0x55,
                ..RefGraphicsSampler::point_clamp()
            },
            RefGraphicsSampler {
                address_u: 4,
                border_color: [0.25; 4],
                ..RefGraphicsSampler::point_clamp()
            },
            RefGraphicsSampler {
                mip_lod_bias: 16.0,
                ..RefGraphicsSampler::point_clamp()
            },
        ] {
            assert!(sampler_desc(raw).is_err());
        }
    }
}
