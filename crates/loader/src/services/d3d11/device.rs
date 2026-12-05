// SPDX-License-Identifier: GPL-3.0-or-later
use super::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, abi::Interface};
use crate::memory::GuestMemory;
use xenora_dxbc::{
    container::{Container, SignatureParameter},
    decode::{Shader, ShaderStage},
};

const MAX_BYTECODE_BYTES: usize = 8 * 1024 * 1024;
const MAX_INPUT_ELEMENTS: u32 = 32;
const MAX_VERTEX_STRIDE: u32 = 2048;

fn read_bytes(memory: &GuestMemory, address: u64, size: usize) -> Result<Vec<u8>, u64> {
    if address == 0 || address.checked_add(size as u64).is_none() {
        return Err(E_POINTER);
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;
    bytes.resize(size, 0);
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| E_POINTER)?;
    Ok(bytes)
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(
        bytes[offset..offset + 4]
            .try_into()
            .expect("fixed-size descriptor"),
    )
}

fn float(bytes: &[u8], offset: usize) -> f32 {
    f32::from_bits(word(bytes, offset))
}

#[derive(Debug)]
pub(super) struct Creation {
    pub feature_level: u32,
    pub flags: u32,
}

impl Creation {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn read(
        adapter: u64,
        driver_type: u32,
        software: u64,
        flags: u32,
        feature_levels: u64,
        level_count: u32,
        sdk_version: u32,
        memory: &GuestMemory,
    ) -> Result<Self, u64> {
        if sdk_version != 7
            || driver_type > 5
            || (adapter != 0 && driver_type != 0)
            || (adapter == 0 && driver_type == 0)
            || (driver_type == 4 && software == 0)
            || (driver_type != 4 && software != 0)
        {
            return Err(E_INVALIDARG);
        }
        if adapter != 0 || driver_type != 1 || software != 0 {
            return Err(E_NOTIMPL);
        }
        if flags & !0x9ef != 0 {
            return Err(E_INVALIDARG);
        }
        if flags & !(0x1 | 0x8 | 0x20 | 0x80) != 0 {
            return Err(E_NOTIMPL);
        }
        let feature_level = if feature_levels == 0 {
            if level_count != 0 {
                return Err(E_INVALIDARG);
            }
            0xb000
        } else {
            if level_count == 0 || level_count > 16 {
                return Err(E_INVALIDARG);
            }
            let list = read_bytes(memory, feature_levels, level_count as usize * 4)?;
            let mut levels = list
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes);
            if levels.clone().any(|level| {
                !matches!(
                    level,
                    0x9100
                        | 0x9200
                        | 0x9300
                        | 0xa000
                        | 0xa100
                        | 0xb000
                        | 0xb100
                        | 0xc000
                        | 0xc100
                        | 0xc200
                )
            }) {
                return Err(E_INVALIDARG);
            }
            // Only the synthetic 11.0 profile is exposed. The guest's list is
            // in preference order; unsupported levels may precede this one.
            levels.find(|&level| level == 0xb000).ok_or(E_NOTIMPL)?
        };
        Ok(Self {
            feature_level,
            flags,
        })
    }
}

#[derive(Debug)]
pub(super) struct ShaderObject {
    pub shader: Shader,
    pub signature: Vec<SignatureParameter>,
    pub outputs: Vec<SignatureParameter>,
}

impl ShaderObject {
    pub(super) fn read(
        bytecode: u64,
        length: u64,
        linkage: u64,
        stage: ShaderStage,
        memory: &GuestMemory,
    ) -> Result<Self, u64> {
        if linkage != 0 {
            return Err(E_NOTIMPL);
        }
        if length < 32 || length > MAX_BYTECODE_BYTES as u64 {
            return Err(E_INVALIDARG);
        }
        let bytes = read_bytes(memory, bytecode, length as usize)?;
        let container = Container::parse(&bytes).map_err(|_| E_INVALIDARG)?;
        let shader = container.shader().map_err(|_| E_INVALIDARG)?;
        if shader.stage != stage {
            return Err(E_INVALIDARG);
        }
        if (shader.major, shader.minor) != (5, 0) {
            return Err(E_NOTIMPL);
        }
        match stage {
            ShaderStage::Compute => {
                let group = shader.thread_group_size().ok_or(E_INVALIDARG)?;
                let constants = super::execute::constant_words(&shader)?;
                xenora_dxbc::msl::compute_msl_bound(
                    &shader,
                    constants,
                    1,
                    group[0] as usize,
                    [1, 1, 1],
                )
                .map_err(|_| E_NOTIMPL)?;
            }
            ShaderStage::Vertex | ShaderStage::Pixel => {
                xenora_dxbc::interp::validate_graphics_stage(&shader).map_err(|_| E_NOTIMPL)?;
            }
            _ => return Err(E_NOTIMPL),
        }
        let signature = container.input_signature().map_err(|_| E_INVALIDARG)?;
        // Parse other signature tables as well, when present; the shader
        // interpreter/compiler still owns admission of executable semantics.
        let outputs = container.output_signature().map_err(|_| E_INVALIDARG)?;
        container.patch_signature().map_err(|_| E_INVALIDARG)?;
        if container.chunk(*b"RDEF").is_some() {
            container.reflection().map_err(|_| E_INVALIDARG)?;
        }
        container.statistics().map_err(|_| E_INVALIDARG)?;
        Ok(Self {
            shader,
            signature,
            outputs,
        })
    }
}

#[derive(Debug)]
pub(super) struct InputElement {
    pub semantic: String,
    pub semantic_index: u32,
    pub format: u32,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub register: u32,
}

#[derive(Debug)]
pub(super) struct InputLayout {
    pub elements: Vec<InputElement>,
    pub signature: Vec<SignatureParameter>,
}

// Type, component count, byte width and natural alignment for the
// supported DXGI vertex formats. Normalized formats deliver float values.
fn vertex_format(format: u32) -> Option<(u32, u32, u32, u32)> {
    Some(match format {
        2 => (3, 4, 16, 4),
        3 => (1, 4, 16, 4),
        4 => (2, 4, 16, 4),
        6 => (3, 3, 12, 4),
        7 => (1, 3, 12, 4),
        8 => (2, 3, 12, 4),
        16 => (3, 2, 8, 4),
        17 => (1, 2, 8, 4),
        18 => (2, 2, 8, 4),
        28 | 31 => (3, 4, 4, 1),
        30 => (1, 4, 4, 1),
        32 => (2, 4, 4, 1),
        41 => (3, 1, 4, 4),
        42 => (1, 1, 4, 4),
        43 => (2, 1, 4, 4),
        _ => return None,
    })
}

fn read_semantic(memory: &GuestMemory, address: u64) -> Result<String, u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    let mut name = String::new();
    for offset in 0..128 {
        let byte = memory
            .read_u8(address.checked_add(offset).ok_or(E_POINTER)?)
            .map_err(|_| E_POINTER)?;
        if byte == 0 {
            return if name.is_empty() {
                Err(E_INVALIDARG)
            } else {
                Ok(name)
            };
        }
        if !byte.is_ascii_alphanumeric() && byte != b'_' {
            return Err(E_INVALIDARG);
        }
        name.push(char::from(byte));
    }
    Err(E_INVALIDARG)
}

impl InputLayout {
    pub(super) fn read(
        memory: &GuestMemory,
        elements: u64,
        count: u32,
        code: u64,
        length: u64,
    ) -> Result<Self, u64> {
        if count > MAX_INPUT_ELEMENTS {
            return Err(E_INVALIDARG);
        }
        let vertex = ShaderObject::read(code, length, 0, ShaderStage::Vertex, memory)?;
        let inputs: Vec<_> = vertex
            .signature
            .iter()
            .filter(|p| !matches!(p.system_value, 6 | 8))
            .collect();
        if count as usize != inputs.len() {
            return Err(E_INVALIDARG);
        }
        if count == 0 {
            return Ok(Self {
                elements: Vec::new(),
                signature: vertex.signature,
            });
        }
        let records = read_bytes(memory, elements, count as usize * 32)?;
        let mut result: Vec<InputElement> = Vec::with_capacity(count as usize);
        let mut slot_ends = [0u32; 32];
        for record in records.as_chunks::<32>().0 {
            let semantic = read_semantic(
                memory,
                u64::from_le_bytes(record[..8].try_into().expect("semantic pointer")),
            )?;
            let semantic_index = word(record, 8);
            let format = word(record, 12);
            let input_slot = word(record, 16);
            let offset = word(record, 20);
            if input_slot >= 32 {
                return Err(E_INVALIDARG);
            }
            if word(record, 24) != 0 || word(record, 28) != 0 {
                return Err(E_NOTIMPL);
            }
            let (component_type, components, width, alignment) =
                vertex_format(format).ok_or(E_NOTIMPL)?;
            let mut matching = inputs.iter().filter(|p| {
                p.name.eq_ignore_ascii_case(&semantic) && p.semantic_index == semantic_index
            });
            let parameter = matching.next().ok_or(E_INVALIDARG)?;
            if matching.next().is_some()
                || parameter.component_type != component_type
                || parameter.mask != (1u8 << components) - 1
                || result.iter().any(|e| {
                    e.register == parameter.register
                        || (e.semantic.eq_ignore_ascii_case(&semantic)
                            && e.semantic_index == semantic_index)
                })
            {
                return Err(E_INVALIDARG);
            }
            let previous = slot_ends[input_slot as usize];
            let aligned_byte_offset = if offset == u32::MAX {
                previous.next_multiple_of(alignment)
            } else {
                offset
            };
            let end = aligned_byte_offset.checked_add(width).ok_or(E_INVALIDARG)?;
            if !aligned_byte_offset.is_multiple_of(alignment) || end > MAX_VERTEX_STRIDE {
                return Err(E_INVALIDARG);
            }
            slot_ends[input_slot as usize] = end;
            result.push(InputElement {
                semantic,
                semantic_index,
                format,
                input_slot,
                aligned_byte_offset,
                register: parameter.register,
            });
        }
        Ok(Self {
            elements: result,
            signature: vertex.signature,
        })
    }
}

#[derive(Debug)]
pub(super) enum StateDesc {
    Sampler(Vec<u8>),
    Rasterizer(Vec<u8>),
    DepthStencil(Vec<u8>),
    Blend(Vec<u8>),
}

fn bool_word(value: u32) -> bool {
    value <= 1
}

fn comparison(value: u32) -> bool {
    (1..=8).contains(&value)
}

fn filter(value: u32) -> bool {
    let base = value & 0x7f;
    value <= 0x1d5 && (base & !0x15 == 0 || base == 0x55)
}

fn blend_factor(value: u32) -> bool {
    matches!(value, 1..=11 | 14..=19)
}

fn blend_op(value: u32) -> bool {
    (1..=5).contains(&value)
}

impl StateDesc {
    pub(super) fn read(memory: &GuestMemory, interface: Interface, ptr: u64) -> Result<Self, u64> {
        match interface {
            Interface::Sampler => {
                let bytes = read_bytes(memory, ptr, 52)?;
                let mode = word(&bytes, 0);
                let anisotropy = word(&bytes, 20);
                if !filter(mode)
                    || !(4..=12)
                        .step_by(4)
                        .all(|offset| (1..=5).contains(&word(&bytes, offset)))
                    || !float(&bytes, 16).is_finite()
                    || !(-16.0..=15.99).contains(&float(&bytes, 16))
                    || ((mode & 0x40 != 0) && !(1..=16).contains(&anisotropy))
                    || anisotropy > 16
                    || !comparison(word(&bytes, 24))
                    || !(28..=40)
                        .step_by(4)
                        .all(|offset| (0.0..=1.0).contains(&float(&bytes, offset)))
                    || float(&bytes, 44).is_nan()
                    || float(&bytes, 48).is_nan()
                    || float(&bytes, 44) > float(&bytes, 48)
                {
                    return Err(E_INVALIDARG);
                }
                Ok(Self::Sampler(bytes))
            }
            Interface::Rasterizer => {
                let bytes = read_bytes(memory, ptr, 40)?;
                if !matches!(word(&bytes, 0), 2 | 3)
                    || !(1..=3).contains(&word(&bytes, 4))
                    || ![8, 24, 28, 32, 36]
                        .iter()
                        .all(|&offset| bool_word(word(&bytes, offset)))
                    || !float(&bytes, 16).is_finite()
                    || !float(&bytes, 20).is_finite()
                {
                    return Err(E_INVALIDARG);
                }
                Ok(Self::Rasterizer(bytes))
            }
            Interface::DepthStencil => {
                let bytes = read_bytes(memory, ptr, 52)?;
                if !bool_word(word(&bytes, 0))
                    || word(&bytes, 4) > 1
                    || !comparison(word(&bytes, 8))
                    || !bool_word(word(&bytes, 12))
                {
                    return Err(E_INVALIDARG);
                }
                if word(&bytes, 12) != 0
                    && !(20..=48)
                        .step_by(4)
                        .all(|offset| comparison(word(&bytes, offset)))
                {
                    return Err(E_INVALIDARG);
                }
                Ok(Self::DepthStencil(bytes))
            }
            Interface::Blend => {
                let bytes = read_bytes(memory, ptr, 264)?;
                if !bool_word(word(&bytes, 0)) || !bool_word(word(&bytes, 4)) {
                    return Err(E_INVALIDARG);
                }
                let targets = if word(&bytes, 4) != 0 { 8 } else { 1 };
                for target in bytes[8..].as_chunks::<32>().0.iter().take(targets) {
                    if !bool_word(word(target, 0)) || target[28] & !0xf != 0 {
                        return Err(E_INVALIDARG);
                    }
                    if word(target, 0) != 0
                        && (![4, 8, 16, 20]
                            .iter()
                            .all(|&offset| blend_factor(word(target, offset)))
                            || ![12, 24]
                                .iter()
                                .all(|&offset| blend_op(word(target, offset))))
                    {
                        return Err(E_INVALIDARG);
                    }
                }
                Ok(Self::Blend(bytes))
            }
            _ => Err(E_INVALIDARG),
        }
    }

    pub(super) fn bytes(&self) -> &[u8] {
        match self {
            Self::Sampler(bytes)
            | Self::Rasterizer(bytes)
            | Self::DepthStencil(bytes)
            | Self::Blend(bytes) => bytes,
        }
    }

    pub(super) fn write(&self, memory: &mut GuestMemory, ptr: u64) -> Result<(), u64> {
        if ptr == 0 {
            return Err(E_POINTER);
        }
        memory.write_bytes(ptr, self.bytes()).map_err(|_| E_POINTER)
    }
}
