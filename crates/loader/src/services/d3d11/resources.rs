// SPDX-License-Identifier: GPL-3.0-or-later
// Original bounded resource profile based on the public Microsoft D3D11
// descriptor, usage, map and resource-copy contracts.
use super::{E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER};
use crate::memory::GuestMemory;

pub(super) const MAX_RESOURCE_BYTES: usize = 64 * 1024 * 1024;
pub(super) const BIND_VERTEX: u32 = 1;
pub(super) const BIND_INDEX: u32 = 2;
pub(super) const BIND_CONSTANT: u32 = 4;
pub(super) const BIND_SRV: u32 = 8;
pub(super) const BIND_RTV: u32 = 32;
pub(super) const BIND_DSV: u32 = 64;
pub(super) const BIND_UAV: u32 = 128;
const OUTPUT_BINDS: u32 = BIND_RTV | BIND_DSV | BIND_UAV;
const CPU_WRITE: u32 = 0x10000;
const CPU_READ: u32 = 0x20000;
const MISC_STRUCTURED: u32 = 0x40;
const MISC_RAW: u32 = 0x20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BufferDesc {
    pub byte_width: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub structure_byte_stride: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Texture2dDesc {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample_count: u32,
    pub sample_quality: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}

fn read_words<const N: usize>(memory: &GuestMemory, address: u64) -> Result<[u32; N], u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    let mut words = [0; N];
    for (index, word) in words.iter_mut().enumerate() {
        let pointer = address.checked_add((index * 4) as u64).ok_or(E_POINTER)?;
        *word = memory.read_u32(pointer).map_err(|_| E_POINTER)?;
    }
    Ok(words)
}

fn write_words(memory: &mut GuestMemory, address: u64, words: &[u32]) -> Result<(), u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    memory.write_bytes(address, &bytes).map_err(|_| E_POINTER)
}

impl BufferDesc {
    pub(super) fn read(memory: &GuestMemory, address: u64) -> Result<Self, u64> {
        let [
            byte_width,
            usage,
            bind_flags,
            cpu_access_flags,
            misc_flags,
            structure_byte_stride,
        ] = read_words(memory, address)?;
        Ok(Self {
            byte_width,
            usage,
            bind_flags,
            cpu_access_flags,
            misc_flags,
            structure_byte_stride,
        })
    }
}

impl Texture2dDesc {
    pub(super) fn read(memory: &GuestMemory, address: u64) -> Result<Self, u64> {
        let [
            width,
            height,
            mip_levels,
            array_size,
            format,
            sample_count,
            sample_quality,
            usage,
            bind_flags,
            cpu_access_flags,
            misc_flags,
        ] = read_words(memory, address)?;
        Ok(Self {
            width,
            height,
            mip_levels,
            array_size,
            format,
            sample_count,
            sample_quality,
            usage,
            bind_flags,
            cpu_access_flags,
            misc_flags,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResourceDesc {
    Buffer(BufferDesc),
    Texture2d(Texture2dDesc),
}

impl ResourceDesc {
    pub(super) fn write(self, memory: &mut GuestMemory, address: u64) -> Result<(), u64> {
        match self {
            Self::Buffer(d) => write_words(
                memory,
                address,
                &[
                    d.byte_width,
                    d.usage,
                    d.bind_flags,
                    d.cpu_access_flags,
                    d.misc_flags,
                    d.structure_byte_stride,
                ],
            ),
            Self::Texture2d(d) => write_words(
                memory,
                address,
                &[
                    d.width,
                    d.height,
                    d.mip_levels,
                    d.array_size,
                    d.format,
                    d.sample_count,
                    d.sample_quality,
                    d.usage,
                    d.bind_flags,
                    d.cpu_access_flags,
                    d.misc_flags,
                ],
            ),
        }
    }

    pub(super) fn usage(self) -> u32 {
        match self {
            Self::Buffer(d) => d.usage,
            Self::Texture2d(d) => d.usage,
        }
    }

    pub(super) fn bind_flags(self) -> u32 {
        match self {
            Self::Buffer(d) => d.bind_flags,
            Self::Texture2d(d) => d.bind_flags,
        }
    }

    fn cpu_access_flags(self) -> u32 {
        match self {
            Self::Buffer(d) => d.cpu_access_flags,
            Self::Texture2d(d) => d.cpu_access_flags,
        }
    }

    pub(super) fn byte_len(self) -> Result<usize, u64> {
        let usage = self.usage();
        let binds = self.bind_flags();
        let cpu = self.cpu_access_flags();
        if match usage {
            0 => cpu != 0,
            1 => cpu != 0 || binds & OUTPUT_BINDS != 0,
            2 => cpu != CPU_WRITE || binds & OUTPUT_BINDS != 0,
            3 => cpu == 0 || cpu & !(CPU_READ | CPU_WRITE) != 0 || binds != 0,
            _ => true,
        } {
            return Err(E_INVALIDARG);
        }
        let size = match self {
            Self::Buffer(d) => {
                if d.byte_width == 0 || binds & BIND_DSV != 0 {
                    return Err(E_INVALIDARG);
                }
                if binds
                    & !(BIND_VERTEX | BIND_INDEX | BIND_CONSTANT | BIND_SRV | BIND_RTV | BIND_UAV)
                    != 0
                {
                    return Err(E_NOTIMPL);
                }
                if binds & BIND_CONSTANT != 0
                    && (binds != BIND_CONSTANT
                        || !d.byte_width.is_multiple_of(16)
                        || d.byte_width > 65536)
                {
                    return Err(E_INVALIDARG);
                }
                if d.misc_flags & !(MISC_STRUCTURED | MISC_RAW) != 0 {
                    return Err(E_NOTIMPL);
                }
                if d.misc_flags == (MISC_STRUCTURED | MISC_RAW) {
                    return Err(E_INVALIDARG);
                }
                if d.misc_flags == MISC_RAW {
                    if cpu != 0
                        || d.structure_byte_stride != 0
                        || !d.byte_width.is_multiple_of(4)
                        || binds & BIND_CONSTANT != 0
                        || binds & (BIND_SRV | BIND_UAV) == 0
                    {
                        return Err(E_INVALIDARG);
                    }
                } else if d.misc_flags == MISC_STRUCTURED {
                    if cpu != 0
                        || d.structure_byte_stride == 0
                        || d.structure_byte_stride > 2048
                        || !d.structure_byte_stride.is_multiple_of(4)
                        || !d.byte_width.is_multiple_of(d.structure_byte_stride)
                        || binds & !(BIND_SRV | BIND_UAV) != 0
                    {
                        return Err(E_INVALIDARG);
                    }
                } else if d.structure_byte_stride != 0 {
                    return Err(E_INVALIDARG);
                }
                d.byte_width as usize
            }
            Self::Texture2d(d) => {
                if d.width == 0 || d.height == 0 || d.array_size == 0 || d.sample_count == 0 {
                    return Err(E_INVALIDARG);
                }
                if d.width > 4096
                    || d.height > 4096
                    || d.mip_levels != 1
                    || d.array_size != 1
                    || d.sample_count != 1
                    || d.sample_quality != 0
                    || d.misc_flags != 0
                {
                    return Err(E_NOTIMPL);
                }
                if binds & !(BIND_SRV | BIND_RTV | BIND_DSV | BIND_UAV) != 0 {
                    return Err(E_NOTIMPL);
                }
                if !matches!(d.format, 28 | 87 | 40 | 41 | 42 | 43 | 45) {
                    return Err(E_NOTIMPL);
                }
                if matches!(d.format, 40 | 45) {
                    if binds & !BIND_DSV != 0 || cpu != 0 {
                        return Err(E_INVALIDARG);
                    }
                } else if binds & BIND_DSV != 0 {
                    return Err(E_INVALIDARG);
                }
                if d.format == 87 && binds & BIND_UAV != 0 {
                    return Err(E_NOTIMPL);
                }
                d.width as usize * d.height as usize * 4
            }
        };
        if size > MAX_RESOURCE_BYTES {
            return Err(E_OUTOFMEMORY);
        }
        Ok(size)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct MapState {
    pub address: u64,
    pub map_type: u32,
}

#[derive(Debug)]
pub(super) struct Resource {
    pub desc: ResourceDesc,
    pub bytes: Vec<u8>,
    pub mapped: Option<MapState>,
}

fn zeroed(size: usize) -> Result<Vec<u8>, u64> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| E_OUTOFMEMORY)?;
    bytes.resize(size, 0);
    Ok(bytes)
}

fn read_data(
    memory: &GuestMemory,
    address: u64,
    row_bytes: usize,
    rows: usize,
    source_pitch: u32,
) -> Result<Vec<u8>, u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    let pitch = if rows == 1 {
        row_bytes
    } else {
        source_pitch as usize
    };
    if pitch < row_bytes {
        return Err(E_INVALIDARG);
    }
    let mut bytes = zeroed(row_bytes * rows)?;
    for (index, row) in bytes.chunks_exact_mut(row_bytes).enumerate() {
        let offset = (index as u64).checked_mul(pitch as u64).ok_or(E_POINTER)?;
        let pointer = address.checked_add(offset).ok_or(E_POINTER)?;
        memory.read_bytes(pointer, row).map_err(|_| E_POINTER)?;
    }
    Ok(bytes)
}

impl Resource {
    pub(super) fn create(
        desc: ResourceDesc,
        initial_data_ptr: u64,
        memory: &GuestMemory,
    ) -> Result<Self, u64> {
        let size = desc.byte_len()?;
        if initial_data_ptr == 0 && desc.usage() == 1 {
            return Err(E_INVALIDARG);
        }
        let bytes = if initial_data_ptr == 0 {
            zeroed(size)?
        } else {
            let [low, high, pitch, _depth_pitch] = read_words(memory, initial_data_ptr)?;
            let address = u64::from(low) | u64::from(high) << 32;
            match desc {
                ResourceDesc::Buffer(_) => read_data(memory, address, size, 1, 0)?,
                ResourceDesc::Texture2d(d) => {
                    if pitch < d.width * 4 {
                        return Err(E_INVALIDARG);
                    }
                    read_data(
                        memory,
                        address,
                        d.width as usize * 4,
                        d.height as usize,
                        pitch,
                    )?
                }
            }
        };
        Ok(Self {
            desc,
            bytes,
            mapped: None,
        })
    }

    pub(super) fn row_pitch(&self) -> u32 {
        match self.desc {
            ResourceDesc::Buffer(d) => d.byte_width,
            ResourceDesc::Texture2d(d) => d.width * 4,
        }
    }

    pub(super) fn validate_map(
        &self,
        subresource: u32,
        map_type: u32,
        map_flags: u32,
    ) -> Result<(), u64> {
        if subresource != 0 || self.mapped.is_some() || map_flags & !0x100000 != 0 {
            return Err(E_INVALIDARG);
        }
        let cpu = self.desc.cpu_access_flags();
        let usage = self.desc.usage();
        let valid = match map_type {
            1 => cpu & CPU_READ != 0,
            2 => usage == 3 && cpu & CPU_WRITE != 0,
            3 => cpu == CPU_READ | CPU_WRITE,
            4 => usage == 2 && cpu == CPU_WRITE,
            5 => {
                usage == 2
                    && cpu == CPU_WRITE
                    && matches!(self.desc, ResourceDesc::Buffer(d) if d.bind_flags & (BIND_VERTEX | BIND_INDEX) != 0 && d.bind_flags & !(BIND_VERTEX | BIND_INDEX) == 0)
            }
            _ => false,
        };
        if !valid || (map_flags != 0 && matches!(map_type, 4 | 5)) {
            return Err(E_INVALIDARG);
        }
        Ok(())
    }

    pub(super) fn validate_copy(&self, source: &Self) -> Result<(), u64> {
        if std::ptr::eq(self, source)
            || self.mapped.is_some()
            || source.mapped.is_some()
            || self.desc.usage() == 1
        {
            return Err(E_INVALIDARG);
        }
        let same_shape = match (self.desc, source.desc) {
            (ResourceDesc::Buffer(d), ResourceDesc::Buffer(s)) => d.byte_width == s.byte_width,
            (ResourceDesc::Texture2d(d), ResourceDesc::Texture2d(s)) => {
                d.width == s.width
                    && d.height == s.height
                    && (d.format == s.format || matches!((d.format, s.format), (40..=43, 40..=43)))
            }
            _ => false,
        };
        if !same_shape {
            return Err(E_INVALIDARG);
        }
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        memory: &GuestMemory,
        subresource: u32,
        box_ptr: u64,
        data_ptr: u64,
        row_pitch: u32,
        _depth_pitch: u32,
    ) -> Result<(), u64> {
        if subresource != 0
            || self.mapped.is_some()
            || self.desc.usage() != 0
            || self.desc.bind_flags() & BIND_DSV != 0
        {
            return Err(E_INVALIDARG);
        }
        if box_ptr != 0 && self.desc.bind_flags() & BIND_CONSTANT != 0 {
            return Err(E_INVALIDARG);
        }
        let (width, height, element_bytes) = match self.desc {
            ResourceDesc::Buffer(d) => (d.byte_width, 1, 1),
            ResourceDesc::Texture2d(d) => (d.width, d.height, 4),
        };
        let [left, top, front, right, bottom, back] = if box_ptr == 0 {
            [0, 0, 0, width, height, 1]
        } else {
            read_words(memory, box_ptr)?
        };
        if left >= right || top >= bottom || front >= back {
            return Ok(());
        }
        if right > width || bottom > height || front != 0 || back != 1 {
            return Err(E_INVALIDARG);
        }
        let row_bytes = (right - left) as usize * element_bytes;
        let rows = (bottom - top) as usize;
        if matches!(self.desc, ResourceDesc::Texture2d(_)) && row_pitch < row_bytes as u32 {
            return Err(E_INVALIDARG);
        }
        let data = read_data(memory, data_ptr, row_bytes, rows, row_pitch)?;
        let pitch = self.row_pitch() as usize;
        for (index, row) in data.chunks_exact(row_bytes).enumerate() {
            let offset = (top as usize + index) * pitch + left as usize * element_bytes;
            self.bytes[offset..offset + row_bytes].copy_from_slice(row);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ViewKind {
    Srv,
    Rtv,
    Dsv,
    Uav,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ViewDesc {
    pub format: u32,
    pub dimension: u32,
    pub first_element: u32,
    pub num_elements: u32,
    pub flags: u32,
}

impl ViewDesc {
    pub(super) fn read(
        resource: &Resource,
        kind: ViewKind,
        memory: &GuestMemory,
        address: u64,
    ) -> Result<Self, u64> {
        let bind = match kind {
            ViewKind::Srv => BIND_SRV,
            ViewKind::Rtv => BIND_RTV,
            ViewKind::Dsv => BIND_DSV,
            ViewKind::Uav => BIND_UAV,
        };
        if resource.desc.bind_flags() & bind == 0 {
            return Err(E_INVALIDARG);
        }
        match resource.desc {
            ResourceDesc::Buffer(d) => {
                if address == 0
                    && d.misc_flags == MISC_STRUCTURED
                    && matches!(kind, ViewKind::Srv | ViewKind::Uav)
                {
                    return Ok(Self {
                        format: 0,
                        dimension: 1,
                        first_element: 0,
                        num_elements: d.byte_width / d.structure_byte_stride,
                        flags: 0,
                    });
                }
                if address == 0 || kind == ViewKind::Dsv {
                    return Err(E_INVALIDARG);
                }
                let [format, dimension, first_element, num_elements] = read_words(memory, address)?;
                let raw_srv = kind == ViewKind::Srv && dimension == 11;
                if dimension != 1 && !raw_srv {
                    return Err(E_NOTIMPL);
                }
                let flags = if kind == ViewKind::Uav || raw_srv {
                    memory
                        .read_u32(address.checked_add(16).ok_or(E_POINTER)?)
                        .map_err(|_| E_POINTER)?
                } else {
                    0
                };
                if flags > 1 {
                    return Err(E_NOTIMPL);
                }
                let stride = if flags == 1 || raw_srv {
                    if format != 39 || flags != 1 || d.misc_flags != MISC_RAW {
                        return Err(E_INVALIDARG);
                    }
                    4
                } else if d.misc_flags == MISC_STRUCTURED {
                    if format != 0 || kind == ViewKind::Rtv {
                        return Err(E_INVALIDARG);
                    }
                    d.structure_byte_stride
                } else {
                    if !matches!(format, 28 | 41 | 42 | 43) {
                        return Err(E_NOTIMPL);
                    }
                    4
                };
                if num_elements == 0
                    || first_element
                        .checked_add(num_elements)
                        .ok_or(E_INVALIDARG)?
                        > d.byte_width / stride
                {
                    return Err(E_INVALIDARG);
                }
                Ok(Self {
                    format,
                    dimension,
                    first_element,
                    num_elements,
                    flags,
                })
            }
            ResourceDesc::Texture2d(d) => {
                // SRV TEX2D uses dimension 4; RTV/UAV TEX2D use 4;
                // the DSV enumeration starts with TEX1D and uses 3.
                let dimension = if kind == ViewKind::Dsv { 3 } else { 4 };
                if address != 0 {
                    let [format, actual_dimension, third] = read_words(memory, address)?;
                    if format != d.format || actual_dimension != dimension {
                        return Err(E_NOTIMPL);
                    }
                    if third != 0 {
                        return Err(E_NOTIMPL);
                    }
                    if matches!(kind, ViewKind::Srv | ViewKind::Dsv) {
                        let tail = memory
                            .read_u32(address.checked_add(12).ok_or(E_POINTER)?)
                            .map_err(|_| E_POINTER)?;
                        if (kind == ViewKind::Srv && tail != 1 && tail != u32::MAX)
                            || (kind == ViewKind::Dsv && tail != 0)
                        {
                            return Err(E_NOTIMPL);
                        }
                    }
                }
                Ok(Self {
                    format: d.format,
                    dimension,
                    first_element: 0,
                    num_elements: 1,
                    flags: 0,
                })
            }
        }
    }
}
