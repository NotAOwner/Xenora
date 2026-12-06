// SPDX-License-Identifier: GPL-3.0-or-later

//! Immediate-context state, resource transfers, and validation of guest data.

use super::{
    D3d11, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, Interface, S_OK,
    ServicesState, arg, resources::*,
};
use crate::{imports::Win64Args, memory::GuestMemory};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) struct StageBindings {
    pub(super) shader: u64,
    pub(super) constants: [u64; 14],
    pub(super) resources: [u64; 128],
    pub(super) samplers: [u64; 16],
}

impl Default for StageBindings {
    fn default() -> Self {
        Self {
            shader: 0,
            constants: [0; 14],
            resources: [0; 128],
            samplers: [0; 16],
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct VertexBinding {
    pub(super) buffer: u64,
    pub(super) stride: u32,
    pub(super) offset: u32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct IndexBinding {
    pub(super) buffer: u64,
    pub(super) format: u32,
    pub(super) offset: u32,
}

#[derive(Clone)]
pub(super) struct Bindings {
    pub(super) vs: StageBindings,
    pub(super) ps: StageBindings,
    pub(super) cs: StageBindings,
    pub(super) uavs: [u64; 8],
    pub(super) layout: u64,
    pub(super) vertex_buffers: [VertexBinding; 32],
    pub(super) index_buffer: IndexBinding,
    pub(super) topology: u32,
    pub(super) render_targets: [u64; 8],
    pub(super) depth_target: u64,
    pub(super) rasterizer: u64,
    pub(super) blend: u64,
    pub(super) blend_factor: [f32; 4],
    pub(super) sample_mask: u32,
    pub(super) depth_stencil: u64,
    pub(super) stencil_ref: u32,
    pub(super) viewports: Vec<[f32; 6]>,
    pub(super) scissors: Vec<[i32; 4]>,
}

impl Default for Bindings {
    fn default() -> Self {
        Self {
            vs: StageBindings::default(),
            ps: StageBindings::default(),
            cs: StageBindings::default(),
            uavs: [0; 8],
            layout: 0,
            vertex_buffers: [VertexBinding::default(); 32],
            index_buffer: IndexBinding::default(),
            topology: 0,
            render_targets: [0; 8],
            depth_target: 0,
            rasterizer: 0,
            blend: 0,
            blend_factor: [1.; 4],
            sample_mask: u32::MAX,
            depth_stencil: 0,
            stencil_ref: 0,
            viewports: Vec::new(),
            scissors: Vec::new(),
        }
    }
}

impl Bindings {
    pub(super) fn retained(&self) -> Vec<u64> {
        let mut addresses = Vec::new();
        for stage in [&self.vs, &self.ps, &self.cs] {
            addresses.push(stage.shader);
            addresses.extend(stage.constants);
            addresses.extend(stage.resources);
            addresses.extend(stage.samplers);
        }
        addresses.extend(self.uavs);
        addresses.extend(self.render_targets);
        addresses.extend(self.vertex_buffers.iter().map(|binding| binding.buffer));
        addresses.extend([
            self.layout,
            self.index_buffer.buffer,
            self.depth_target,
            self.rasterizer,
            self.blend,
            self.depth_stencil,
        ]);
        addresses.retain(|&address| address != 0);
        addresses
    }

    fn stage(&self, method: &str) -> Result<&StageBindings, u64> {
        match method.get(..2) {
            Some("VS") => Ok(&self.vs),
            Some("PS") => Ok(&self.ps),
            Some("CS") => Ok(&self.cs),
            _ => Err(E_NOTIMPL),
        }
    }

    fn stage_mut(&mut self, method: &str) -> Result<&mut StageBindings, u64> {
        match method.get(..2) {
            Some("VS") => Ok(&mut self.vs),
            Some("PS") => Ok(&mut self.ps),
            Some("CS") => Ok(&mut self.cs),
            _ => Err(E_NOTIMPL),
        }
    }
}

fn device(d: &D3d11, context: u64) -> Result<u64, u64> {
    d.live(context)
        .and_then(|object| object.device)
        .ok_or(E_INVALIDARG)
}

fn validate(d: &D3d11, device: u64, address: u64, interface: Interface) -> Result<(), u64> {
    if address != 0
        && !d
            .live(address)
            .is_some_and(|object| object.device == Some(device) && object.interface == interface)
    {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

fn validate_resource(d: &D3d11, device: u64, address: u64) -> Result<(), u64> {
    let object = d.live(address).ok_or(E_INVALIDARG)?;
    if object.device != Some(device) {
        return Err(E_INVALIDARG);
    }
    d.resource(address)?;
    Ok(())
}

fn validate_buffer(d: &D3d11, device: u64, address: u64, bind: u32) -> Result<(), u64> {
    validate(d, device, address, Interface::Buffer)?;
    if address != 0 && d.resource(address)?.desc.bind_flags() & bind == 0 {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

fn commit(d: &mut D3d11, context: u64, next: Bindings) -> Result<(), u64> {
    let mut changes: BTreeMap<u64, i64> = BTreeMap::new();
    for address in next.retained() {
        *changes.entry(address).or_default() += 1;
    }
    for address in d.context(context)?.retained() {
        *changes.entry(address).or_default() -= 1;
    }
    for (&address, &delta) in &changes {
        let object = d.live(address).ok_or(E_INVALIDARG)?;
        if i64::from(object.refs) + delta > i64::from(u32::MAX) {
            return Err(E_OUTOFMEMORY);
        }
    }
    for (&address, &delta) in &changes {
        for _ in 0..delta {
            d.add_ref(address)?;
        }
    }
    *d.context_mut(context)? = next;
    for (&address, &delta) in &changes {
        for _ in 0..-delta {
            d.release(address)?;
        }
    }
    Ok(())
}

fn ptr(memory: &GuestMemory, base: u64, index: usize) -> Result<u64, u64> {
    if base == 0 {
        return Err(E_POINTER);
    }
    memory
        .read_u64(base.checked_add(index as u64 * 8).ok_or(E_POINTER)?)
        .map_err(|_| E_POINTER)
}

fn word(memory: &GuestMemory, base: u64, index: usize) -> Result<u32, u64> {
    if base == 0 {
        return Err(E_POINTER);
    }
    memory
        .read_u32(base.checked_add(index as u64 * 4).ok_or(E_POINTER)?)
        .map_err(|_| E_POINTER)
}

fn read_words<const N: usize>(memory: &GuestMemory, base: u64) -> Result<[u32; N], u64> {
    let mut values = [0; N];
    for (index, value) in values.iter_mut().enumerate() {
        *value = word(memory, base, index)?;
    }
    Ok(values)
}

fn store_words(memory: &mut GuestMemory, base: u64, values: &[u32]) -> Result<(), u64> {
    if base == 0 {
        return Err(E_POINTER);
    }
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    memory.write_bytes(base, &bytes).map_err(|_| E_POINTER)
}

fn range(start: u32, count: u32, max: usize) -> Result<std::ops::Range<usize>, u64> {
    let start = start as usize;
    let end = start
        .checked_add(count as usize)
        .filter(|&end| end <= max)
        .ok_or(E_INVALIDARG)?;
    Ok(start..end)
}

fn is_output(d: &D3d11, b: &Bindings, resource: u64) -> bool {
    b.render_targets
        .iter()
        .chain(&b.uavs)
        .copied()
        .chain([b.depth_target])
        .any(|view| view != 0 && d.view_resource(view) == Ok(resource))
}

/// A resource bound for output cannot simultaneously be shader input. The
/// admitted view profile conservatively treats any same-resource views as
/// overlapping, including buffers with distinct element ranges.
fn unbind_inputs(d: &D3d11, b: &mut Bindings, resource: u64) -> u64 {
    let mut count = 0;
    for stage in [&mut b.vs, &mut b.ps, &mut b.cs] {
        for slot in &mut stage.resources {
            if *slot != 0 && d.view_resource(*slot) == Ok(resource) {
                *slot = 0;
                count += 1;
            }
        }
    }
    for slot in &mut b.vertex_buffers {
        if slot.buffer == resource {
            slot.buffer = 0;
            count += 1;
        }
    }
    if b.index_buffer.buffer == resource {
        b.index_buffer.buffer = 0;
        count += 1;
    }
    count
}

fn set_stage_slots(
    d: &D3d11,
    b: &mut Bindings,
    dev: u64,
    method: &str,
    args: &Win64Args,
    memory: &GuestMemory,
) -> Result<u64, u64> {
    let mut conflicts = 0;
    let (maximum, interface) = if method.ends_with("ConstantBuffers") {
        (14, Interface::Buffer)
    } else if method.ends_with("ShaderResources") {
        (128, Interface::ShaderResourceView)
    } else {
        (16, Interface::Sampler)
    };
    let slots = range(args.rdx as u32, args.r8 as u32, maximum)?;
    let mut values = Vec::with_capacity(slots.len());
    for i in 0..slots.len() {
        let mut value = ptr(memory, args.r9, i)?;
        if interface == Interface::Buffer {
            validate_buffer(d, dev, value, BIND_CONSTANT)?;
        } else {
            validate(d, dev, value, interface)?;
        }
        if interface == Interface::ShaderResourceView
            && value != 0
            && is_output(d, b, d.view_resource(value)?)
        {
            value = 0;
            conflicts += 1;
        }
        values.push(value);
    }
    let stage = b.stage_mut(method)?;
    match interface {
        Interface::Buffer => stage.constants[slots].copy_from_slice(&values),
        Interface::ShaderResourceView => stage.resources[slots].copy_from_slice(&values),
        _ => stage.samplers[slots].copy_from_slice(&values),
    }
    Ok(conflicts)
}

fn unique_outputs(d: &D3d11, b: &Bindings) -> Result<Vec<u64>, u64> {
    let mut resources = Vec::new();
    for view in b
        .render_targets
        .iter()
        .chain(&b.uavs)
        .copied()
        .chain([b.depth_target])
        .filter(|&v| v != 0)
    {
        let resource = d.view_resource(view)?;
        if resources.contains(&resource) {
            return Err(E_INVALIDARG);
        }
        resources.push(resource);
    }
    Ok(resources)
}

fn set_targets(
    d: &D3d11,
    b: &mut Bindings,
    dev: u64,
    args: &Win64Args,
    memory: &GuestMemory,
) -> Result<(), u64> {
    let slots = range(0, args.rdx as u32, b.render_targets.len())?;
    let mut values = [0; 8];
    for slot in slots {
        let view = ptr(memory, args.r8, slot)?;
        validate(d, dev, view, Interface::RenderTargetView)?;
        values[slot] = view;
    }
    validate(d, dev, args.r9, Interface::DepthStencilView)?;
    b.render_targets = values;
    b.depth_target = args.r9;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn set_uavs(
    d: &D3d11,
    b: &mut Bindings,
    dev: u64,
    start: u32,
    count: u32,
    array: u64,
    _counts: u64,
    memory: &GuestMemory,
) -> Result<(), u64> {
    let slots = range(start, count, b.uavs.len())?;
    for (i, slot) in slots.enumerate() {
        let view = ptr(memory, array, i)?;
        validate(d, dev, view, Interface::UnorderedAccessView)?;
        // Initial counts apply only to APPEND/COUNTER UAVs, neither of
        // which can be created in the admitted descriptor profile.
        b.uavs[slot] = view;
    }
    Ok(())
}

pub(super) fn read_resource_bytes(
    d: &D3d11,
    state: &ServicesState,
    address: u64,
) -> Result<Vec<u8>, u64> {
    let object = d.live(address).ok_or(E_INVALIDARG)?;
    let resource = d.resource(address)?;
    if resource.mapped.is_some() {
        return Err(E_INVALIDARG);
    }
    if let Some(surface) = object.surface {
        let mut pixels = state
            .graphics
            .lock()
            .expect("graphics state")
            .dxgi_read_surface_frame(surface)
            .map_err(|_| E_FAIL)?;
        if matches!(resource.desc,ResourceDesc::Texture2d(desc) if desc.format==87) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        return Ok(pixels);
    }
    Ok(resource.bytes.clone())
}

pub(super) fn write_resource_bytes(
    d: &mut D3d11,
    state: &ServicesState,
    address: u64,
    bytes: &[u8],
) -> Result<(), u64> {
    let surface = d.live(address).ok_or(E_INVALIDARG)?.surface;
    let resource = d.resource_mut(address)?;
    if resource.mapped.is_some()
        || resource.bytes.len() != bytes.len()
        || resource.desc.usage() == 1
    {
        return Err(E_INVALIDARG);
    }
    if let Some(surface) = surface {
        let mut bytes = bytes.to_vec();
        if matches!(resource.desc,ResourceDesc::Texture2d(desc) if desc.format==87) {
            for pixel in bytes.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        state
            .graphics
            .lock()
            .expect("graphics state")
            .dxgi_write_surface_frame(surface, &bytes)
            .map_err(|_| E_FAIL)?;
    } else {
        resource.bytes.copy_from_slice(bytes);
    }
    Ok(())
}

fn map(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    args: &Win64Args,
    memory: &mut GuestMemory,
) -> Result<u64, u64> {
    validate_resource(d, dev, args.rdx)?;
    let flags = arg(args, memory, 4)? as u32;
    let out = arg(args, memory, 5)?;
    if out == 0 {
        return Err(E_POINTER);
    }
    memory.check_write(out, 16).map_err(|_| E_POINTER)?;
    memory.write_bytes(out, &[0; 16]).map_err(|_| E_POINTER)?;
    let resource = d.resource(args.rdx)?;
    let map_type = args.r9 as u32;
    resource.validate_map(args.r8 as u32, map_type, flags)?;
    let row = resource.row_pitch();
    let size = resource.bytes.len();
    let initial = if map_type == 4 {
        vec![0; size]
    } else {
        read_resource_bytes(d, state, args.rdx)?
    };
    let heap = d.heap.ok_or(E_OUTOFMEMORY)?;
    let mapped = memory
        .map_heap_allocation(heap, size)
        .map_err(|_| E_OUTOFMEMORY)?;
    let result = (|| {
        memory
            .write_bytes(mapped, &initial)
            .map_err(|_| E_POINTER)?;
        let mut data = [0; 16];
        data[..8].copy_from_slice(&mapped.to_le_bytes());
        data[8..12].copy_from_slice(&row.to_le_bytes());
        data[12..].copy_from_slice(&(size as u32).to_le_bytes());
        memory.write_bytes(out, &data).map_err(|_| E_POINTER)?;
        Ok::<(), u64>(())
    })();
    if let Err(error) = result {
        memory.release_heap_allocation(heap, mapped);
        return Err(error);
    }
    d.resource_mut(args.rdx)?.mapped = Some(MapState {
        address: mapped,
        map_type,
    });
    Ok(S_OK)
}

fn unmap(d: &mut D3d11, dev: u64, args: &Win64Args, memory: &mut GuestMemory) -> Result<u64, u64> {
    validate_resource(d, dev, args.rdx)?;
    if args.r8 as u32 != 0 {
        return Err(E_INVALIDARG);
    }
    let heap = d.heap.ok_or(E_FAIL)?;
    let resource = d.resource_mut(args.rdx)?;
    let mapped = resource.mapped.ok_or(E_INVALIDARG)?;
    if mapped.map_type != 1 {
        let mut bytes = vec![0; resource.bytes.len()];
        memory
            .read_bytes(mapped.address, &mut bytes)
            .map_err(|_| E_POINTER)?;
        resource.bytes = bytes;
    }
    resource.mapped = None;
    memory.release_heap_allocation(heap, mapped.address);
    Ok(S_OK)
}

fn copy_all(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    dst: u64,
    src: u64,
) -> Result<u64, u64> {
    validate_resource(d, dev, dst)?;
    validate_resource(d, dev, src)?;
    d.resource(dst)?.validate_copy(d.resource(src)?)?;
    let bytes = read_resource_bytes(d, state, src)?;
    write_resource_bytes(d, state, dst, &bytes)?;
    Ok(S_OK)
}

fn copy_region(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    args: &Win64Args,
    memory: &GuestMemory,
) -> Result<u64, u64> {
    let dst = args.rdx;
    let src = arg(args, memory, 6)?;
    validate_resource(d, dev, dst)?;
    validate_resource(d, dev, src)?;
    let dst_resource = d.resource(dst)?;
    let src_resource = d.resource(src)?;
    if dst == src
        || dst_resource.mapped.is_some()
        || src_resource.mapped.is_some()
        || dst_resource.desc.usage() == 1
        || args.r8 as u32 != 0
        || arg(args, memory, 7)? as u32 != 0
        || arg(args, memory, 5)? as u32 != 0
    {
        return Err(E_INVALIDARG);
    }
    let (dw, dh, sw, sh, element) = match (dst_resource.desc, src_resource.desc) {
        (ResourceDesc::Buffer(a), ResourceDesc::Buffer(b)) => (a.byte_width, 1, b.byte_width, 1, 1),
        (ResourceDesc::Texture2d(a), ResourceDesc::Texture2d(b))
            if a.format == b.format || matches!((a.format, b.format), (41..=43, 41..=43)) =>
        {
            (a.width, a.height, b.width, b.height, 4)
        }
        _ => return Err(E_INVALIDARG),
    };
    let box_ptr = arg(args, memory, 8)?;
    let [left, top, front, right, bottom, back] = if box_ptr == 0 {
        [0, 0, 0, sw, sh, 1]
    } else {
        read_words(memory, box_ptr)?
    };
    if left >= right || top >= bottom || front >= back {
        return Ok(S_OK);
    }
    let x = args.r9 as u32;
    let y = arg(args, memory, 4)? as u32;
    if right > sw
        || bottom > sh
        || front != 0
        || back != 1
        || x.checked_add(right - left).is_none_or(|end| end > dw)
        || y.checked_add(bottom - top).is_none_or(|end| end > dh)
    {
        return Err(E_INVALIDARG);
    }
    if dst_resource.desc.bind_flags() & BIND_CONSTANT != 0
        && (box_ptr != 0 || x != 0 || y != 0 || dw != sw)
    {
        return Err(E_INVALIDARG);
    }
    let source = read_resource_bytes(d, state, src)?;
    let mut destination = read_resource_bytes(d, state, dst)?;
    let size = (right - left) as usize * element;
    for row in 0..(bottom - top) as usize {
        let src_offset = ((top as usize + row) * sw as usize + left as usize) * element;
        let dst_offset = ((y as usize + row) * dw as usize + x as usize) * element;
        destination[dst_offset..dst_offset + size]
            .copy_from_slice(&source[src_offset..src_offset + size]);
    }
    write_resource_bytes(d, state, dst, &destination)?;
    Ok(S_OK)
}

fn update(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    args: &Win64Args,
    memory: &GuestMemory,
) -> Result<u64, u64> {
    validate_resource(d, dev, args.rdx)?;
    let ptr = arg(args, memory, 4)?;
    let row = arg(args, memory, 5)? as u32;
    let depth = arg(args, memory, 6)? as u32;
    let resource = d.resource(args.rdx)?;
    let mut staging = Resource {
        desc: resource.desc,
        bytes: read_resource_bytes(d, state, args.rdx)?,
        mapped: resource.mapped,
    };
    staging.update(memory, args.r8 as u32, args.r9, ptr, row, depth)?;
    write_resource_bytes(d, state, args.rdx, &staging.bytes)?;
    Ok(S_OK)
}

fn normalized(value: f32) -> Result<u8, u64> {
    if !value.is_finite() {
        return Err(E_INVALIDARG);
    }
    Ok((value.clamp(0., 1.) * 255.).round_ties_even() as u8)
}

fn clear_rtv(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    view: u64,
    color_ptr: u64,
    memory: &GuestMemory,
) -> Result<u64, u64> {
    validate(d, dev, view, Interface::RenderTargetView)?;
    let resource = d.view_resource(view)?;
    let [r, g, b, a] = read_words::<4>(memory, color_ptr)?.map(f32::from_bits);
    let mut color = [
        normalized(r)?,
        normalized(g)?,
        normalized(b)?,
        normalized(a)?,
    ];
    let desc = d.resource(resource)?.desc;
    match desc {
        ResourceDesc::Texture2d(desc) if desc.format == 28 => {}
        ResourceDesc::Texture2d(desc) if desc.format == 87 => color.swap(0, 2),
        _ => return Err(E_NOTIMPL),
    }
    let mut bytes = read_resource_bytes(d, state, resource)?;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.copy_from_slice(&color);
    }
    write_resource_bytes(d, state, resource, &bytes)?;
    Ok(S_OK)
}

#[allow(clippy::too_many_arguments)]
fn clear_uav(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    view: u64,
    ptr: u64,
    memory: &GuestMemory,
    float: bool,
) -> Result<u64, u64> {
    validate(d, dev, view, Interface::UnorderedAccessView)?;
    let res = d.view_resource(view)?;
    let super::Kind::View(v) = &d.live(view).ok_or(E_INVALIDARG)?.kind else {
        return Err(E_INVALIDARG);
    };
    let desc = d.resource(res)?.desc;
    let values = read_words::<4>(memory, ptr)?;
    let (offset, length, value) = match desc {
        ResourceDesc::Buffer(b)
            if b.structure_byte_stride == 4
                || (b.structure_byte_stride == 0 && matches!(v.desc.format, 41..=43)) =>
        {
            if float != (v.desc.format == 41) {
                return Err(E_INVALIDARG);
            }
            (
                v.desc.first_element as usize * 4,
                v.desc.num_elements as usize * 4,
                values[0].to_le_bytes(),
            )
        }
        ResourceDesc::Texture2d(t) if matches!(t.format, 41..=43) => {
            if float != (t.format == 41) {
                return Err(E_INVALIDARG);
            }
            (
                0,
                t.width as usize * t.height as usize * 4,
                values[0].to_le_bytes(),
            )
        }
        _ => return Err(E_NOTIMPL),
    };
    let mut bytes = read_resource_bytes(d, state, res)?;
    let target = bytes.get_mut(offset..offset + length).ok_or(E_INVALIDARG)?;
    for word in target.as_chunks_mut::<4>().0 {
        word.copy_from_slice(&value);
    }
    write_resource_bytes(d, state, res, &bytes)?;
    Ok(S_OK)
}

fn clear_depth(
    d: &mut D3d11,
    state: &ServicesState,
    dev: u64,
    args: &Win64Args,
    memory: &GuestMemory,
) -> Result<u64, u64> {
    validate(d, dev, args.rdx, Interface::DepthStencilView)?;
    let resource = d.view_resource(args.rdx)?;
    let ResourceDesc::Texture2d(desc) = d.resource(resource)?.desc else {
        return Err(E_INVALIDARG);
    };
    let flags = args.r8 as u32;
    let depth = f32::from_bits(args.r9 as u32);
    let stencil = arg(args, memory, 4)? as u8;
    if flags == 0
        || flags & !3 != 0
        || (desc.format == 40 && flags & 2 != 0)
        || (flags & 1 != 0 && !depth.is_finite())
    {
        return Err(E_INVALIDARG);
    }
    let mut bytes = read_resource_bytes(d, state, resource)?;
    for pixel in bytes.as_chunks_mut::<4>().0 {
        match desc.format {
            40 => pixel.copy_from_slice(&depth.clamp(0., 1.).to_le_bytes()),
            45 => {
                if flags & 1 != 0 {
                    let depth =
                        (f64::from(depth.clamp(0., 1.)) * 16777215.).round_ties_even() as u32;
                    pixel[..3].copy_from_slice(&depth.to_le_bytes()[..3]);
                }
                if flags & 2 != 0 {
                    pixel[3] = stencil;
                }
            }
            _ => return Err(E_NOTIMPL),
        }
    }
    write_resource_bytes(d, state, resource, &bytes)?;
    Ok(S_OK)
}

fn get_objects(
    d: &mut D3d11,
    memory: &mut GuestMemory,
    base: u64,
    values: &[u64],
) -> Result<(), u64> {
    if values.is_empty() {
        return Ok(());
    }
    if base == 0 {
        return Err(E_POINTER);
    }
    memory
        .check_write(base, values.len() * 8)
        .map_err(|_| E_POINTER)?;
    let mut counts: BTreeMap<u64, u32> = BTreeMap::new();
    for &value in values.iter().filter(|&&value| value != 0) {
        *counts.entry(value).or_default() += 1;
    }
    for (&value, &count) in &counts {
        if d.live(value)
            .and_then(|obj| obj.refs.checked_add(count))
            .is_none()
        {
            return Err(E_OUTOFMEMORY);
        }
    }
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    memory.write_bytes(base, &bytes).map_err(|_| E_POINTER)?;
    for (&value, &count) in &counts {
        for _ in 0..count {
            d.add_ref(value)?;
        }
    }
    Ok(())
}

fn get_stage(
    d: &mut D3d11,
    b: &Bindings,
    method: &str,
    args: &Win64Args,
    memory: &mut GuestMemory,
) -> Result<u64, u64> {
    let s = b.stage(method)?;
    if method.ends_with("GetShader") {
        if args.r9 != 0 {
            memory.write_u32(args.r9, 0).map_err(|_| E_POINTER)?;
        }
        get_objects(d, memory, args.rdx, &[s.shader])?;
    } else {
        let array: &[u64] = if method.ends_with("ConstantBuffers") {
            &s.constants
        } else if method.ends_with("ShaderResources") {
            &s.resources
        } else {
            &s.samplers
        };
        let slots = range(args.rdx as u32, args.r8 as u32, array.len())?;
        get_objects(d, memory, args.r9, &array[slots])?;
    }
    Ok(S_OK)
}

pub(super) fn call(
    d: &mut D3d11,
    state: &ServicesState,
    method: &str,
    address: u64,
    args: &Win64Args,
    memory: &mut GuestMemory,
) -> Result<u64, u64> {
    let dev = device(d, address)?;
    match method {
        "Map" => return map(d, state, dev, args, memory),
        "Unmap" => return unmap(d, dev, args, memory),
        "CopyResource" => return copy_all(d, state, dev, args.rdx, args.r8),
        "CopySubresourceRegion" => return copy_region(d, state, dev, args, memory),
        "UpdateSubresource" => return update(d, state, dev, args, memory),
        "ClearRenderTargetView" => return clear_rtv(d, state, dev, args.rdx, args.r8, memory),
        "ClearUnorderedAccessViewUint" | "ClearUnorderedAccessViewFloat" => {
            return clear_uav(
                d,
                state,
                dev,
                args.rdx,
                args.r8,
                memory,
                method.ends_with("Float"),
            );
        }
        "ClearDepthStencilView" => return clear_depth(d, state, dev, args, memory),
        "Draw" => {
            return super::execute::draw(
                d,
                state,
                address,
                args.rdx as u32,
                args.r8 as u32,
                0,
                false,
            );
        }
        "DrawIndexed" => {
            return super::execute::draw(
                d,
                state,
                address,
                args.rdx as u32,
                args.r8 as u32,
                args.r9 as i32,
                true,
            );
        }
        "Dispatch" => {
            return super::execute::dispatch(
                d,
                state,
                address,
                [args.rdx as u32, args.r8 as u32, args.r9 as u32],
            );
        }
        "Flush" | "GetType" | "GetContextFlags" => return Ok(0),
        _ => {}
    }
    let mut b = d.context(address)?.clone();
    if method.get(2..5) == Some("Get")
        && matches!(method.get(..2), Some("VS" | "PS" | "CS"))
        && method != "CSGetUnorderedAccessViews"
    {
        return get_stage(d, &b, method, args, memory);
    }
    let mut conflicts = 0;
    match method {
        "VSSetShader" | "PSSetShader" | "CSSetShader" => {
            if args.r8 != 0 || args.r9 as u32 != 0 {
                return Err(E_NOTIMPL);
            }
            let interface = match method {
                "VSSetShader" => Interface::VertexShader,
                "PSSetShader" => Interface::PixelShader,
                _ => Interface::ComputeShader,
            };
            validate(d, dev, args.rdx, interface)?;
            b.stage_mut(method)?.shader = args.rdx;
        }
        "VSSetConstantBuffers"
        | "PSSetConstantBuffers"
        | "CSSetConstantBuffers"
        | "VSSetShaderResources"
        | "PSSetShaderResources"
        | "CSSetShaderResources"
        | "VSSetSamplers"
        | "PSSetSamplers"
        | "CSSetSamplers" => {
            conflicts += set_stage_slots(d, &mut b, dev, method, args, memory)?;
        }
        "CSSetUnorderedAccessViews" => {
            set_uavs(
                d,
                &mut b,
                dev,
                args.rdx as u32,
                args.r8 as u32,
                args.r9,
                arg(args, memory, 4)?,
                memory,
            )?;
            for resource in unique_outputs(d, &b)? {
                conflicts += unbind_inputs(d, &mut b, resource);
            }
        }
        "IASetInputLayout" => {
            validate(d, dev, args.rdx, Interface::InputLayout)?;
            b.layout = args.rdx;
        }
        "IASetVertexBuffers" => {
            let slots = range(args.rdx as u32, args.r8 as u32, b.vertex_buffers.len())?;
            let strides = arg(args, memory, 4)?;
            let offsets = arg(args, memory, 5)?;
            for (i, slot) in slots.enumerate() {
                let mut buffer = ptr(memory, args.r9, i)?;
                validate_buffer(d, dev, buffer, BIND_VERTEX)?;
                if buffer != 0 && is_output(d, &b, buffer) {
                    buffer = 0;
                    conflicts += 1;
                }
                b.vertex_buffers[slot] = VertexBinding {
                    buffer,
                    stride: word(memory, strides, i)?,
                    offset: word(memory, offsets, i)?,
                };
            }
        }
        "IASetIndexBuffer" => {
            validate_buffer(d, dev, args.rdx, BIND_INDEX)?;
            let format = args.r8 as u32;
            let offset = args.r9 as u32;
            if args.rdx != 0
                && (!matches!(format, 42 | 57)
                    || !offset.is_multiple_of(if format == 42 { 4 } else { 2 }))
            {
                return Err(E_INVALIDARG);
            }
            let mut buffer = args.rdx;
            if buffer != 0 && is_output(d, &b, buffer) {
                buffer = 0;
                conflicts += 1;
            }
            b.index_buffer = IndexBinding {
                buffer,
                format,
                offset,
            };
        }
        "IASetPrimitiveTopology" => {
            if !matches!(
                args.rdx as u32,
                0 | 1 | 2 | 3 | 4 | 5 | 10 | 11 | 12 | 13 | 33..=64
            ) {
                return Err(E_INVALIDARG);
            }
            b.topology = args.rdx as u32;
        }
        "OMSetRenderTargets" => {
            set_targets(d, &mut b, dev, args, memory)?;
            for resource in unique_outputs(d, &b)? {
                conflicts += unbind_inputs(d, &mut b, resource);
            }
        }
        "OMSetBlendState" => {
            validate(d, dev, args.rdx, Interface::Blend)?;
            b.blend = args.rdx;
            b.blend_factor = if args.r8 == 0 {
                [1.; 4]
            } else {
                read_words::<4>(memory, args.r8)?.map(f32::from_bits)
            };
            if b.blend_factor.iter().any(|v| !v.is_finite()) {
                return Err(E_INVALIDARG);
            }
            b.sample_mask = args.r9 as u32;
        }
        "OMSetDepthStencilState" => {
            validate(d, dev, args.rdx, Interface::DepthStencil)?;
            b.depth_stencil = args.rdx;
            b.stencil_ref = args.r8 as u32;
        }
        "RSSetState" => {
            validate(d, dev, args.rdx, Interface::Rasterizer)?;
            b.rasterizer = args.rdx;
        }
        "RSSetViewports" => {
            let count = args.rdx as u32;
            if count > 16 {
                return Err(E_INVALIDARG);
            }
            let mut viewports = Vec::with_capacity(count as usize);
            for i in 0..count {
                let vp = read_words::<6>(
                    memory,
                    args.r8.checked_add(u64::from(i) * 24).ok_or(E_POINTER)?,
                )?
                .map(f32::from_bits);
                if vp.iter().any(|v| !v.is_finite())
                    || vp[2] < 0.
                    || vp[3] < 0.
                    || !(0. ..=1.).contains(&vp[4])
                    || !(vp[4]..=1.).contains(&vp[5])
                {
                    return Err(E_INVALIDARG);
                }
                viewports.push(vp);
            }
            b.viewports = viewports;
        }
        "RSSetScissorRects" => {
            let count = args.rdx as u32;
            if count > 16 {
                return Err(E_INVALIDARG);
            }
            let mut scissors = Vec::with_capacity(count as usize);
            for i in 0..count {
                let rect = read_words::<4>(
                    memory,
                    args.r8.checked_add(u64::from(i) * 16).ok_or(E_POINTER)?,
                )?
                .map(|value| value as i32);
                if rect[0] > rect[2] || rect[1] > rect[3] {
                    return Err(E_INVALIDARG);
                }
                scissors.push(rect);
            }
            b.scissors = scissors;
        }
        "ClearState" => b = Bindings::default(),
        "IAGetInputLayout" => {
            get_objects(d, memory, args.rdx, &[b.layout])?;
            return Ok(S_OK);
        }
        "IAGetIndexBuffer" => {
            if args.r8 != 0 {
                store_words(memory, args.r8, &[b.index_buffer.format])?;
            }
            if args.r9 != 0 {
                store_words(memory, args.r9, &[b.index_buffer.offset])?;
            }
            if args.rdx != 0 {
                get_objects(d, memory, args.rdx, &[b.index_buffer.buffer])?;
            }
            return Ok(S_OK);
        }
        "IAGetVertexBuffers" => {
            let slots = range(args.rdx as u32, args.r8 as u32, b.vertex_buffers.len())?;
            let slots = &b.vertex_buffers[slots];
            let strides = arg(args, memory, 4)?;
            let offsets = arg(args, memory, 5)?;
            if strides != 0 {
                store_words(
                    memory,
                    strides,
                    &slots.iter().map(|b| b.stride).collect::<Vec<_>>(),
                )?;
            }
            if offsets != 0 {
                store_words(
                    memory,
                    offsets,
                    &slots.iter().map(|b| b.offset).collect::<Vec<_>>(),
                )?;
            }
            if args.r9 != 0 {
                get_objects(
                    d,
                    memory,
                    args.r9,
                    &slots.iter().map(|b| b.buffer).collect::<Vec<_>>(),
                )?;
            }
            return Ok(S_OK);
        }
        "IAGetPrimitiveTopology" => {
            store_words(memory, args.rdx, &[b.topology])?;
            return Ok(S_OK);
        }
        "CSGetUnorderedAccessViews" => {
            let slots = range(args.rdx as u32, args.r8 as u32, b.uavs.len())?;
            get_objects(d, memory, args.r9, &b.uavs[slots])?;
            return Ok(S_OK);
        }
        "OMGetRenderTargets" => {
            let slots = range(0, args.rdx as u32, b.render_targets.len())?;
            if args.r8 != 0 {
                get_objects(d, memory, args.r8, &b.render_targets[slots])?;
            }
            if args.r9 != 0 {
                get_objects(d, memory, args.r9, &[b.depth_target])?;
            }
            return Ok(S_OK);
        }
        "OMGetBlendState" => {
            if args.r8 != 0 {
                store_words(memory, args.r8, &b.blend_factor.map(f32::to_bits))?;
            }
            if args.r9 != 0 {
                store_words(memory, args.r9, &[b.sample_mask])?;
            }
            if args.rdx != 0 {
                get_objects(d, memory, args.rdx, &[b.blend])?;
            }
            return Ok(S_OK);
        }
        "OMGetDepthStencilState" => {
            if args.r8 != 0 {
                store_words(memory, args.r8, &[b.stencil_ref])?;
            }
            if args.rdx != 0 {
                get_objects(d, memory, args.rdx, &[b.depth_stencil])?;
            }
            return Ok(S_OK);
        }
        "RSGetState" => {
            get_objects(d, memory, args.rdx, &[b.rasterizer])?;
            return Ok(S_OK);
        }
        "RSGetViewports" | "RSGetScissorRects" => {
            let rows: Vec<Vec<u32>> = if method == "RSGetViewports" {
                b.viewports
                    .iter()
                    .map(|v| v.map(f32::to_bits).to_vec())
                    .collect()
            } else {
                b.scissors
                    .iter()
                    .map(|r| r.map(|v| v as u32).to_vec())
                    .collect()
            };
            let capacity = word(memory, args.rdx, 0)? as usize;
            if capacity > 16 {
                return Err(E_INVALIDARG);
            }
            if args.r8 != 0 {
                let width = if method == "RSGetViewports" { 6 } else { 4 };
                let mut words = vec![0; capacity * width];
                for (dst, src) in words.chunks_exact_mut(width).zip(rows.iter()) {
                    dst.copy_from_slice(src);
                }
                store_words(memory, args.r8, &words)?;
            }
            store_words(memory, args.rdx, &[rows.len() as u32])?;
            return Ok(S_OK);
        }
        _ => return Err(E_NOTIMPL),
    }
    commit(d, address, b)?;
    d.binding_conflicts = d.binding_conflicts.saturating_add(conflicts);
    Ok(S_OK)
}
