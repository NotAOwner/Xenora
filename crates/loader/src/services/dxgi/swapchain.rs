// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded, headless HWND flip presentation on Xenora's synthetic graphics queue.
//! Descriptor layouts follow the public Microsoft Learn DXGI documentation.

use super::{
    DXGI_ERROR_INVALID_CALL, DXGI_ERROR_UNSUPPORTED, DxgiState, E_NOINTERFACE, E_NOTIMPL,
    E_OUTOFMEMORY, E_POINTER, IID_OBJECT, IID_UNKNOWN, ObjectKind, S_OK, expose, guid, read_guid,
    write_output,
};
use crate::cpu::CpuState;
use crate::graphics::{GraphicsError, GraphicsHandle};
use crate::imports::{ImportRegistry, ServiceStatus, Win64Args};
use crate::memory::GuestMemory;
use crate::services::{ServicesState, events, user32};

const IID_DEVICE_SUBOBJECT: [u8; 16] = guid(
    0x3d3e0379,
    0xf9de,
    0x4d58,
    [0xbb, 0x6c, 0x18, 0xd6, 0x29, 0x92, 0xf1, 0xa6],
);
const IID_SWAP_CHAIN: [u8; 16] = guid(
    0x310d36a0,
    0xd2e7,
    0x4c0a,
    [0xaa, 0x04, 0x6a, 0x9d, 0x23, 0xb8, 0x88, 0x6a],
);
const IID_SWAP_CHAIN1: [u8; 16] = guid(
    0x790a45f7,
    0x0d42,
    0x4876,
    [0x98, 0x3a, 0x0a, 0x55, 0xcf, 0xe6, 0xf4, 0xaa],
);
const IID_SWAP_CHAIN2: [u8; 16] = guid(
    0xa8be2ac4,
    0x199f,
    0x4946,
    [0xb3, 0x31, 0x79, 0x59, 0x9f, 0xb9, 0x8d, 0xe7],
);
const IID_SWAP_CHAIN3: [u8; 16] = guid(
    0x94d99bdb,
    0xf1f8,
    0x4ab0,
    [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1],
);
const IID_SURFACE: [u8; 16] = guid(
    0xcafcb56c,
    0x6ac3,
    0x4889,
    [0xbf, 0x47, 0x9e, 0x23, 0xbb, 0xd2, 0x60, 0xec],
);
const LATENCY_WAITABLE: u32 = 64;
const RENDER_TARGET_OUTPUT: u32 = 0x20;
const PRESENT_TEST: u32 = 1;
const PRESENT_DO_NOT_WAIT: u32 = 8;
const E_FAIL: u64 = 0x8000_4005;

#[derive(Clone, Copy)]
struct Description {
    width: u32,
    height: u32,
    format: u32,
    count: u32,
    scaling: u32,
    effect: u32,
    alpha: u32,
    flags: u32,
}

impl Description {
    fn from_guest(memory: &GuestMemory, ptr: u64, extent: [u32; 2]) -> Result<Self, u64> {
        // DXGI_SWAP_CHAIN_DESC1 has twelve consecutive DWORD fields.
        let mut bytes = [0; 48];
        if ptr == 0 {
            return Err(DXGI_ERROR_INVALID_CALL);
        }
        if memory.read_bytes(ptr, &mut bytes).is_err() {
            return Err(E_POINTER);
        }
        let field =
            |index: usize| u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
        let desc = Self {
            width: if field(0) == 0 { extent[0] } else { field(0) },
            height: if field(1) == 0 { extent[1] } else { field(1) },
            format: field(2),
            count: field(7),
            scaling: field(8),
            effect: field(9),
            alpha: field(10),
            flags: field(11),
        };
        if field(3) != 0
            || field(4) != 1
            || field(5) != 0
            || field(6) != RENDER_TARGET_OUTPUT
            || !matches!(desc.scaling, 0 | 1)
            || !matches!(desc.effect, 3 | 4)
            || !matches!(desc.alpha, 0 | 3)
            || desc.flags & !LATENCY_WAITABLE != 0
            || !desc.valid_buffers()
        {
            return Err(DXGI_ERROR_INVALID_CALL);
        }
        Ok(desc)
    }

    fn valid_buffers(self) -> bool {
        (1..=512).contains(&self.width)
            && (1..=512).contains(&self.height)
            && (2..=3).contains(&self.count)
            && matches!(self.format, 28 | 87)
    }

    fn desc1(self) -> [u8; 48] {
        let fields = [
            self.width,
            self.height,
            self.format,
            0,
            1,
            0,
            RENDER_TARGET_OUTPUT,
            self.count,
            self.scaling,
            self.effect,
            self.alpha,
            self.flags,
        ];
        let mut bytes = [0; 48];
        for (field, dst) in fields
            .into_iter()
            .zip(bytes.as_chunks_mut::<4>().0.iter_mut())
        {
            dst.copy_from_slice(&field.to_le_bytes());
        }
        bytes
    }

    fn legacy(self, hwnd: u64) -> [u8; 72] {
        let mut bytes = [0; 72];
        // DXGI_MODE_DESC (28 bytes), sample description, usage, count,
        // aligned HWND and three DWORDs with zero padding.
        for (index, field) in [
            (0, self.width),
            (4, self.height),
            (12, 1),
            (16, self.format),
            (28, 1),
            (36, RENDER_TARGET_OUTPUT),
            (40, self.count),
            (56, 1),
            (60, self.effect),
            (64, self.flags),
        ] {
            bytes[index..index + 4].copy_from_slice(&field.to_le_bytes());
        }
        bytes[48..56].copy_from_slice(&hwnd.to_le_bytes());
        bytes
    }

    fn surface(self) -> [u8; 20] {
        let mut bytes = [0; 20];
        for (field, dst) in [self.width, self.height, self.format, 1, 0]
            .into_iter()
            .zip(bytes.as_chunks_mut::<4>().0.iter_mut())
        {
            dst.copy_from_slice(&field.to_le_bytes());
        }
        bytes
    }
}

pub(super) struct SwapChain {
    pub(super) hwnd: u64,
    queue: GraphicsHandle,
    desc: Description,
    buffers: Vec<GraphicsHandle>,
    surfaces: [u64; 3],
    index: usize,
    presents: u64,
    refreshes: u32,
    qpc: u64,
    maximum_latency: u32,
    latency: Option<events::DxgiLatencySignal>,
}

pub(super) struct Surface {
    desc: Description,
}

pub(super) fn supported(kind: &ObjectKind, iid: &[u8; 16]) -> bool {
    match kind {
        ObjectKind::SwapChain(_) => matches!(
            *iid,
            IID_DEVICE_SUBOBJECT
                | IID_SWAP_CHAIN
                | IID_SWAP_CHAIN1
                | IID_SWAP_CHAIN2
                | IID_SWAP_CHAIN3
        ),
        ObjectKind::Surface(_) => matches!(*iid, IID_DEVICE_SUBOBJECT | IID_SURFACE),
        _ => false,
    }
}

pub(super) fn release(state: &ServicesState, address: u64, kind: ObjectKind) {
    match kind {
        ObjectKind::SwapChain(chain) => {
            if let Some(latency) = chain.latency {
                latency.close(state);
            }
            state.graphics.lock().unwrap().dxgi_destroy_back_buffers(
                chain.queue,
                &chain.buffers,
                (!chain.buffers.is_empty()).then_some(address),
            );
        }
        ObjectKind::Surface(_) => state
            .graphics
            .lock()
            .unwrap()
            .dxgi_unbind_surface_alias(address),
        _ => {}
    }
}

fn chain(d: &DxgiState, address: u64) -> Option<&SwapChain> {
    match &d.live(address)?.kind {
        ObjectKind::SwapChain(chain) => Some(chain),
        _ => None,
    }
}

fn chain_mut(d: &mut DxgiState, address: u64) -> Option<&mut SwapChain> {
    match &mut d.live_mut(address)?.kind {
        ObjectKind::SwapChain(chain) => Some(chain),
        _ => None,
    }
}

fn put(memory: &mut GuestMemory, address: u64, bytes: &[u8]) -> u64 {
    if address != 0 && memory.write_bytes(address, bytes).is_ok() {
        S_OK
    } else {
        E_POINTER
    }
}

fn graphics_error(error: GraphicsError) -> u64 {
    match error {
        GraphicsError::InvalidQueueHandle
        | GraphicsError::InvalidDescriptor
        | GraphicsError::InvalidResourceHandle
        | GraphicsError::ResourceLifetimeViolation => DXGI_ERROR_INVALID_CALL,
        GraphicsError::Unsupported(_) => DXGI_ERROR_UNSUPPORTED,
        _ => E_FAIL,
    }
}

pub(super) fn create_swapchain(
    _: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    if !write_output(memory, args.r9, 0) {
        E_POINTER
    } else {
        E_NOTIMPL
    }
}

pub(super) fn create_swapchain_for_hwnd(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Ok(output) = args.get(6, memory) else {
        return E_POINTER;
    };
    if output == 0 {
        return DXGI_ERROR_INVALID_CALL;
    }
    if !write_output(memory, output, 0) {
        return E_POINTER;
    }
    if !matches!(
        d.live(args.rcx).map(|obj| &obj.kind),
        Some(ObjectKind::Factory { .. })
    ) {
        return DXGI_ERROR_INVALID_CALL;
    }
    let (Ok(fullscreen), Ok(restrict_output)) = (args.get(4, memory), args.get(5, memory)) else {
        return E_POINTER;
    };
    if fullscreen != 0 || restrict_output != 0 {
        return DXGI_ERROR_UNSUPPORTED;
    }
    let Some(extent) = user32::dxgi_client_extent(state, args.r8) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    if d.has_swapchain_for_hwnd(args.r8) {
        return DXGI_ERROR_INVALID_CALL;
    }
    let desc = match Description::from_guest(memory, args.r9, extent) {
        Ok(desc) => desc,
        Err(error) => return error,
    };
    let queue = GraphicsHandle::from_u64(args.rdx);
    if let Err(error) = state.graphics.lock().unwrap().dxgi_validate_queue(queue) {
        return graphics_error(error);
    }
    let address = match d.create(
        memory,
        ObjectKind::SwapChain(SwapChain {
            hwnd: args.r8,
            queue,
            desc,
            buffers: Vec::new(),
            surfaces: [0; 3],
            index: 0,
            presents: 0,
            refreshes: 0,
            qpc: 0,
            maximum_latency: 1,
            latency: None,
        }),
        Some(args.rcx),
    ) {
        Ok(address) => address,
        Err(error) => return error,
    };
    // Release rolls back the parent reference and any completed allocations.
    let result = (|| {
        if desc.flags & LATENCY_WAITABLE != 0 {
            chain_mut(d, address).unwrap().latency =
                Some(events::create_dxgi_latency_signal(state, cpu.gs_base, 1)?);
        }
        let buffers = state
            .graphics
            .lock()
            .unwrap()
            .dxgi_create_back_buffers(queue, desc.width, desc.height, desc.count, desc.format)
            .map_err(graphics_error)?;
        chain_mut(d, address).unwrap().buffers = buffers;
        if !write_output(memory, output, address) {
            return Err(E_POINTER);
        }
        Ok(S_OK)
    })();
    match result {
        Ok(status) => status,
        Err(error) => {
            d.release(state, address);
            error
        }
    }
}

fn get_buffer(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    if !write_output(memory, args.r9, 0) {
        return E_POINTER;
    }
    let Some(iid) = read_guid(memory, args.r8) else {
        return E_POINTER;
    };
    if !matches!(
        iid,
        IID_UNKNOWN | IID_OBJECT | IID_DEVICE_SUBOBJECT | IID_SURFACE
    ) {
        return E_NOINTERFACE;
    }
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let index = args.rdx as u32 as usize;
    let Some(&buffer) = chain.buffers.get(index) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let existing = chain.surfaces[index];
    let desc = chain.desc;
    let address = if d.live(existing).is_some() {
        if d.add_ref(existing).is_none() {
            return E_OUTOFMEMORY;
        }
        existing
    } else {
        let result = if existing == 0 {
            d.create(
                memory,
                ObjectKind::Surface(Surface { desc }),
                Some(args.rcx),
            )
        } else {
            d.revive_surface(existing, Surface { desc }, args.rcx)
        };
        let address = match result {
            Ok(address) => address,
            Err(error) => return error,
        };
        let result = state
            .graphics
            .lock()
            .unwrap()
            .dxgi_bind_surface_alias(address, buffer);
        if let Err(error) = result {
            d.release(state, address);
            return graphics_error(error);
        }
        chain_mut(d, args.rcx).unwrap().surfaces[index] = address;
        address
    };
    if !write_output(memory, args.r9, address) {
        d.release(state, address);
        return E_POINTER;
    }
    S_OK
}

fn present(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain_mut(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let sync = args.rdx as u32;
    let flags = args.r8 as u32;
    if sync > 4
        || flags & !(PRESENT_TEST | PRESENT_DO_NOT_WAIT) != 0
        || user32::dxgi_client_extent(state, chain.hwnd).is_none()
    {
        return DXGI_ERROR_INVALID_CALL;
    }
    if flags & PRESENT_TEST != 0 {
        return match state.graphics.lock().unwrap().dxgi_validate_present(
            chain.queue,
            chain.buffers[chain.index],
            chain.desc.format,
        ) {
            Ok(()) => S_OK,
            Err(error) => graphics_error(error),
        };
    }
    let Some(sequence) = chain.presents.checked_add(1) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let result = state.graphics.lock().unwrap().dxgi_present(
        chain.queue,
        chain.buffers[chain.index],
        args.rcx,
        sequence,
        chain.desc.format,
    );
    if let Err(error) = result {
        return graphics_error(error);
    }
    chain.presents = sequence;
    chain.refreshes = chain.refreshes.wrapping_add(sync.max(1));
    chain.qpc = state.clock.performance_count();
    chain.index = (chain.index + 1) % chain.buffers.len();
    if let Some(latency) = &chain.latency {
        latency.release_credit(state);
    }
    S_OK
}

fn present1(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    cpu: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    // Win64 DXGI_PRESENT_PARAMETERS: UINT, pad, three pointers.
    let mut bytes = [0; 32];
    if args.r9 == 0 || memory.read_bytes(args.r9, &mut bytes).is_err() {
        return E_POINTER;
    }
    if bytes[..4].iter().chain(&bytes[8..]).any(|byte| *byte != 0) {
        return DXGI_ERROR_UNSUPPORTED;
    }
    present(d, state, args, cpu, memory)
}

fn resize_buffers(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(old) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    if old
        .surfaces
        .iter()
        .any(|&address| d.live(address).is_some())
    {
        return DXGI_ERROR_INVALID_CALL;
    }
    let Some(extent) = user32::dxgi_client_extent(state, old.hwnd) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let (Ok(format), Ok(flags)) = (args.get(4, memory), args.get(5, memory)) else {
        return E_POINTER;
    };
    let mut desc = old.desc;
    desc.width = if args.r8 as u32 == 0 {
        extent[0]
    } else {
        args.r8 as u32
    };
    desc.height = if args.r9 as u32 == 0 {
        extent[1]
    } else {
        args.r9 as u32
    };
    if args.rdx as u32 != 0 {
        desc.count = args.rdx as u32;
    }
    if format as u32 != 0 {
        desc.format = format as u32;
    }
    if flags as u32 != desc.flags || !desc.valid_buffers() {
        return DXGI_ERROR_INVALID_CALL;
    }
    let buffers = match state.graphics.lock().unwrap().dxgi_resize_back_buffers(
        old.queue,
        &old.buffers,
        desc.width,
        desc.height,
        desc.count,
        desc.format,
    ) {
        Ok(buffers) => buffers,
        Err(error) => return graphics_error(error),
    };
    let chain = chain_mut(d, args.rcx).unwrap();
    chain.buffers = buffers;
    chain.desc = desc;
    chain.surfaces = [0; 3];
    chain.index = 0;
    S_OK
}

fn get_desc(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    put(memory, args.rdx, &chain.desc.legacy(chain.hwnd))
}

fn get_desc1(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    put(memory, args.rdx, &chain.desc.desc1())
}

fn get_surface_desc(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(ObjectKind::Surface(surface)) = d.live(args.rcx).map(|object| &object.kind) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    put(memory, args.rdx, &surface.desc.surface())
}

fn get_hwnd(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    put(memory, args.rdx, &chain.hwnd.to_le_bytes())
}

fn get_last_present_count(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    put(memory, args.rdx, &(chain.presents as u32).to_le_bytes())
}

fn get_frame_statistics(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    // Synthetic synchronous counts; no monitor vblank or GPU timestamp.
    let mut bytes = [0; 32];
    bytes[..4].copy_from_slice(&(chain.presents as u32).to_le_bytes());
    bytes[4..8].copy_from_slice(&chain.refreshes.to_le_bytes());
    bytes[8..12].copy_from_slice(&chain.refreshes.to_le_bytes());
    bytes[16..24].copy_from_slice(&chain.qpc.to_le_bytes());
    put(memory, args.rdx, &bytes)
}

fn get_index(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    chain(d, args.rcx).map_or(0, |chain| chain.index as u64)
}

fn get_latency_handle(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    chain(d, args.rcx)
        .and_then(|chain| chain.latency.as_ref())
        .map_or(0, events::DxgiLatencySignal::handle)
}

fn get_max_latency(
    d: &mut DxgiState,
    _: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    memory: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    if chain.latency.is_none() {
        return DXGI_ERROR_INVALID_CALL;
    }
    put(memory, args.rdx, &chain.maximum_latency.to_le_bytes())
}

fn set_max_latency(
    d: &mut DxgiState,
    state: &ServicesState,
    args: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    let Some(chain) = chain_mut(d, args.rcx) else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let Some(latency) = &chain.latency else {
        return DXGI_ERROR_INVALID_CALL;
    };
    let value = args.rdx as u32;
    if !(1..=3).contains(&value) {
        return DXGI_ERROR_INVALID_CALL;
    }
    latency.set_maximum(state, value);
    chain.maximum_latency = value;
    S_OK
}

fn unsupported(
    _: &mut DxgiState,
    _: &ServicesState,
    _: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    E_NOTIMPL
}

fn false_result(
    _: &mut DxgiState,
    _: &ServicesState,
    _: &Win64Args,
    _: &mut CpuState,
    _: &mut GuestMemory,
) -> u64 {
    0
}

/// Pace synchronous (non-test) presents on the guest clock. On scheduler
/// resumption the pending sleep is consumed before any presentation state
/// changes; competing guest threads can invalidate the HWND in the meantime.
fn expose_paced_present(
    registry: &mut ImportRegistry,
    state: &std::sync::Arc<ServicesState>,
    name: &str,
    method: super::Method,
) -> u64 {
    let shared = std::sync::Arc::clone(state);
    registry.register_with_status(
        super::INTERNAL,
        name,
        ServiceStatus::Partial,
        move |args: &Win64Args, cpu: &mut CpuState, memory: &mut GuestMemory| {
            let sync = args.rdx as u32;
            if (1..=4).contains(&sync) && args.r8 as u32 == 0 {
                crate::services::sysinfo::sleep_typed(
                    &shared,
                    cpu.gs_base,
                    sync * super::SYNTHETIC_REFRESH_MS,
                )?;
            }
            let mut d = shared.dxgi.lock().expect("DXGI state");
            Ok(method(&mut d, &shared, args, cpu, memory))
        },
    );
    let index = registry
        .service_index(super::INTERNAL, name)
        .expect("registered DXGI present");
    registry.dynamic_trampolines().expose(index)
}

pub(super) fn register(
    registry: &mut ImportRegistry,
    state: &std::sync::Arc<ServicesState>,
    common: [u64; 7],
) -> (Vec<u64>, Vec<u64>) {
    let mut swapchain = common.to_vec();
    let mut surface = common.to_vec();
    let paced_present = expose_paced_present(registry, state, "SwapChain_Present", present);
    let paced_present1 = expose_paced_present(registry, state, "SwapChain1_Present1", present1);
    let mut slot = |name, method: super::Method| expose(registry, name, state, method);
    let get_device = slot("DeviceSubObject_GetDevice", unsupported);
    swapchain.extend([
        get_device, // IDXGIDeviceSubObject, slot 7
        paced_present,
        slot("SwapChain_GetBuffer", get_buffer),
        slot("SwapChain_SetFullscreenState", unsupported),
        slot("SwapChain_GetFullscreenState", unsupported),
        slot("SwapChain_GetDesc", get_desc),
        slot("SwapChain_ResizeBuffers", resize_buffers),
        slot("SwapChain_ResizeTarget", unsupported),
        slot("SwapChain_GetContainingOutput", unsupported),
        slot("SwapChain_GetFrameStatistics", get_frame_statistics),
        slot("SwapChain_GetLastPresentCount", get_last_present_count),
        // IDXGISwapChain1, slots 18–28.
        slot("SwapChain1_GetDesc1", get_desc1),
        slot("SwapChain1_GetFullscreenDesc", unsupported),
        slot("SwapChain1_GetHwnd", get_hwnd),
        slot("SwapChain1_GetCoreWindow", unsupported),
        paced_present1,
        slot("SwapChain1_IsTemporaryMonoSupported", false_result),
        slot("SwapChain1_GetRestrictToOutput", unsupported),
        slot("SwapChain1_SetBackgroundColor", unsupported),
        slot("SwapChain1_GetBackgroundColor", unsupported),
        slot("SwapChain1_SetRotation", unsupported),
        slot("SwapChain1_GetRotation", unsupported),
        // IDXGISwapChain2, slots 29–35.
        slot("SwapChain2_SetSourceSize", unsupported),
        slot("SwapChain2_GetSourceSize", unsupported),
        slot("SwapChain2_SetMaximumFrameLatency", set_max_latency),
        slot("SwapChain2_GetMaximumFrameLatency", get_max_latency),
        slot(
            "SwapChain2_GetFrameLatencyWaitableObject",
            get_latency_handle,
        ),
        slot("SwapChain2_SetMatrixTransform", unsupported),
        slot("SwapChain2_GetMatrixTransform", unsupported),
        // IDXGISwapChain3, slots 36–39.
        slot("SwapChain3_GetCurrentBackBufferIndex", get_index),
        slot("SwapChain3_CheckColorSpaceSupport", unsupported),
        slot("SwapChain3_SetColorSpace1", unsupported),
        slot("SwapChain3_ResizeBuffers1", unsupported),
    ]);
    surface.extend([
        get_device,
        slot("Surface_GetDesc", get_surface_desc),
        slot("Surface_Map", unsupported),
        slot("Surface_Unmap", unsupported),
    ]);
    (swapchain, surface)
}
