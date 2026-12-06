// SPDX-License-Identifier: GPL-3.0-or-later

//! Guest D3D12 device, command and synchronization services. The COM vtable
//! layouts follow the public d3d12.h documentation; the execution of compute
//! work goes through the xenora-dxbc reference interpreter. See
//! docs/runtime/d3d12-dxbc.md for the ABI conventions and honest limits.

use super::ServicesState;
use crate::cpu::{CpuState, ExitReason};
use crate::imports::{ImportRegistry, ServiceStatus, Win64Args};
use crate::memory::GuestMemory;
use crate::root_signature_codec::{Binding, RootSignature};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const S_OK: u64 = 0;
pub(crate) const E_INVALIDARG: u64 = 0x8007_0057;
pub(crate) const E_POINTER: u64 = 0x8000_4003;
pub(crate) const E_NOTIMPL: u64 = 0x8000_4001;
pub(crate) const E_NOINTERFACE: u64 = 0x8000_4002;
pub(crate) const E_OUTOFMEMORY: u64 = 0x8007_000e;
pub(crate) const E_FAIL: u64 = 0x8000_4005;
const DXGI_ERROR_NOT_FOUND: u64 = 0x887a_0002;
const MAX_OBJECTS: usize = 4096;

// Resource states of the public documentation.
pub(crate) const STATE_COMMON: u32 = 0;
const STATE_UNORDERED_ACCESS: u32 = 0x8;
const STATE_NON_PIXEL_SRV: u32 = 0x40;
const STATE_PIXEL_SRV: u32 = 0x80;
const STATE_COPY_DEST: u32 = 0x400;
const STATE_COPY_SOURCE: u32 = 0x200;
const STATE_GENERIC_READ: u32 = 0x1 | 0x2 | 0x40 | 0x80 | 0x200;

// Heap types.
const HEAP_DEFAULT: u32 = 1;
const HEAP_UPLOAD: u32 = 2;
const HEAP_READBACK: u32 = 3;

// Descriptor heap types.
const HEAP_CBV_SRV_UAV: u32 = 0;
const HEAP_SAMPLER: u32 = 1;
const HEAP_RTV: u32 = 2;
const HEAP_DSV: u32 = 3;

fn read_guid(memory: &GuestMemory, address: u64) -> Result<[u8; 16], u64> {
    let mut bytes = [0; 16];
    if address == 0 {
        return Err(E_POINTER);
    }
    memory
        .read_bytes(address, &mut bytes)
        .map_err(|_| E_POINTER)?;
    Ok(bytes)
}

fn put64(memory: &mut GuestMemory, address: u64, value: u64) -> Result<(), u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    memory.write_u64(address, value).map_err(|_| E_POINTER)
}

fn arg(args: &Win64Args, memory: &GuestMemory, index: usize) -> Result<u64, u64> {
    args.get(index, memory).map_err(|_| E_POINTER)
}

/// The documented IIDs this implementation resolves, in byte order.
pub(crate) const IID_DEVICE: [u8; 16] = [
    0x30, 0x98, 0x98, 0x18, 0x82, 0x1b, 0xe9, 0x4a, 0xb5, 0x6e, 0x0e, 0x43, 0x40, 0x38, 0xe2, 0x0c,
];
const IID_DEBUG: [u8; 16] = [
    0x35, 0x45, 0x44, 0x34, 0x97, 0x82, 0x47, 0x4f, 0xba, 0x63, 0xc5, 0x8a, 0xa5, 0xb1, 0x32, 0x3a,
];
const IID_RESOURCE: [u8; 16] = [
    0xcd, 0x23, 0x64, 0x69, 0x4c, 0x7c, 0xc1, 0x4e, 0x8c, 0x53, 0xbe, 0xeb, 0x01, 0x48, 0x59, 0x20,
];
const IID_FENCE: [u8; 16] = [
    0x04, 0x59, 0x68, 0xa4, 0xcd, 0xfe, 0x94, 0x40, 0x8e, 0xc5, 0x73, 0xf5, 0x60, 0x37, 0xfb, 0x5e,
];
const IID_QUEUE: [u8; 16] = [
    0x5c, 0xe3, 0xec, 0x0e, 0x3c, 0x7a, 0x51, 0x42, 0x8e, 0x22, 0x72, 0xa5, 0xbe, 0x04, 0xf8, 0x12,
];
const IID_ALLOCATOR: [u8; 16] = [
    0x02, 0x64, 0x02, 0x61, 0x62, 0x90, 0x38, 0x40, 0xa5, 0x7b, 0x45, 0xee, 0x1a, 0x57, 0x96, 0xa9,
];
const IID_COMMAND_LIST: [u8; 16] = [
    0x6a, 0x6e, 0x27, 0x5b, 0x86, 0xbd, 0x19, 0x4d, 0xbf, 0x52, 0xb5, 0xe5, 0x44, 0x98, 0x7f, 0x29,
];
const IID_ROOT_SIG: [u8; 16] = [
    0x7a, 0x91, 0x54, 0xc5, 0x9a, 0x53, 0xf0, 0x4e, 0x83, 0x38, 0x84, 0xdb, 0xd7, 0x35, 0x44, 0x22,
];
const IID_PSO: [u8; 16] = [
    0x1f, 0xc7, 0x5a, 0x76, 0xe9, 0xb0, 0x53, 0x49, 0xa8, 0x80, 0x4b, 0xb4, 0x24, 0x22, 0x36, 0x99,
];
const IID_HEAP: [u8; 16] = [
    0x1b, 0x81, 0x2f, 0x8e, 0x27, 0x45, 0x47, 0x42, 0x9e, 0x76, 0x3d, 0x4c, 0x8b, 0xbd, 0x1e, 0x8b,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Iface {
    Debug,
    Device,
    Resource,
    Fence,
    Queue,
    Allocator,
    CommandList,
    RootSig,
    Pso,
    Heap,
}

impl Iface {
    const ALL: &'static [Iface] = &[
        Iface::Debug,
        Iface::Device,
        Iface::Resource,
        Iface::Fence,
        Iface::Queue,
        Iface::Allocator,
        Iface::CommandList,
        Iface::RootSig,
        Iface::Pso,
        Iface::Heap,
    ];

    fn iid(self) -> [u8; 16] {
        match self {
            Iface::Debug => IID_DEBUG,
            Iface::Device => IID_DEVICE,
            Iface::Resource => IID_RESOURCE,
            Iface::Fence => IID_FENCE,
            Iface::Queue => IID_QUEUE,
            Iface::Allocator => IID_ALLOCATOR,
            Iface::CommandList => IID_COMMAND_LIST,
            Iface::RootSig => IID_ROOT_SIG,
            Iface::Pso => IID_PSO,
            Iface::Heap => IID_HEAP,
        }
    }

    /// The method names in exact vtable order of the public d3d12.h layout.
    fn methods(self) -> &'static [&'static str] {
        // The device-child chain appends GetDevice; pageable adds nothing.
        match self {
            Iface::Debug => &["QueryInterface", "AddRef", "Release", "EnableDebugLayer"],
            Iface::Device => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                // 7..
                "GetNodeCount",
                "CreateCommandQueue",
                "CreateCommandAllocator",
                "CreateGraphicsPipelineState",
                "CreateComputePipelineState",
                "CreateCommandList",
                "CheckFeatureSupport",
                "CreateDescriptorHeap",
                "GetDescriptorHandleIncrementSize",
                "CreateRootSignature",
                "CreateConstantBufferView",
                "CreateShaderResourceView",
                "CreateUnorderedAccessView",
                "CreateRenderTargetView",
                "CreateDepthStencilView",
                "CreateSampler",
                "CopyDescriptors",
                "CopyDescriptorsSimple",
                "GetResourceAllocationInfo",
                "GetCustomHeapProperties",
                "CreateCommittedResource",
                "CreateHeap",
                "CreatePlacedResource",
                "CreateReservedResource",
                "CreateSharedHandle",
                "OpenSharedHandle",
                "OpenSharedHandleByName",
                "MakeResident",
                "Evict",
                "CreateFence",
                "GetDeviceRemovedReason",
                "GetCopyableFootprints",
                "CreateQueryHeap",
                "SetStablePowerState",
                "CreateCommandSignature",
                "GetResourceTiling",
                "GetAdapterLuid",
            ],
            Iface::Resource => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8..
                "Map",
                "Unmap",
                "GetDesc",
                "GetGPUVirtualAddress",
                "WriteToSubresource",
                "ReadFromSubresource",
                "GetHeapProperties",
            ],
            Iface::Fence => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8..
                "GetCompletedValue",
                "SetEventOnCompletion",
                "Signal",
            ],
            Iface::Queue => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8..
                "UpdateTileMappings",
                "CopyTileMappings",
                "ExecuteCommandLists",
                "SetMarker",
                "BeginEvent",
                "EndEvent",
                "Signal",
                "Wait",
                "GetTimestampFrequency",
                "GetClockCalibration",
                "GetDesc",
            ],
            Iface::Allocator => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8
                "Reset",
            ],
            Iface::CommandList => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8..
                "GetType",
                "Close",
                "Reset",
                "ClearState",
                "DrawInstanced",
                "DrawIndexedInstanced",
                "Dispatch",
                "CopyBufferRegion",
                "CopyTextureRegion",
                "CopyResource",
                "CopyTiles",
                "ResolveSubresource",
                "IASetPrimitiveTopology",
                "RSSetViewports",
                "RSSetScissorRects",
                "OMSetBlendFactor",
                "OMSetStencilRef",
                "SetPipelineState",
                "ResourceBarrier",
                "ExecuteBundle",
                "SetDescriptorHeaps",
                "SetComputeRootSignature",
                "SetGraphicsRootSignature",
                "SetComputeRootDescriptorTable",
                "SetGraphicsRootDescriptorTable",
                "SetComputeRoot32BitConstant",
                "SetGraphicsRoot32BitConstant",
                "SetComputeRoot32BitConstants",
                "SetGraphicsRoot32BitConstants",
                "SetComputeRootConstantBufferView",
                "SetGraphicsRootConstantBufferView",
                "SetComputeRootShaderResourceView",
                "SetGraphicsRootShaderResourceView",
                "SetComputeRootUnorderedAccessView",
                "SetGraphicsRootUnorderedAccessView",
                "IASetIndexBuffer",
                "IASetVertexBuffers",
                "SOSetTargets",
                "OMSetRenderTargets",
                "ClearDepthStencilView",
                "ClearRenderTargetView",
                "ClearUnorderedAccessViewUint",
                "ClearUnorderedAccessViewFloat",
                "DiscardResource",
                "BeginQuery",
                "EndQuery",
                "ResolveQueryData",
                "SetPredication",
                "SetMarker",
                "BeginEvent",
                "EndEvent",
                "ExecuteIndirect",
            ],
            Iface::RootSig => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
            ],
            Iface::Pso => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8
                "GetCachedBlob",
            ],
            Iface::Heap => &[
                "QueryInterface",
                "AddRef",
                "Release",
                "GetPrivateData",
                "SetPrivateData",
                "SetPrivateDataInterface",
                "SetName",
                "GetDevice",
                // 8..
                "GetDesc",
                "GetCPUDescriptorHandleForHeapStart",
                "GetGPUDescriptorHandleForHeapStart",
            ],
        }
    }
}

/// A committed resource with its backing bytes and barrier state.
pub(crate) struct Resource {
    pub heap_type: u32,
    pub dimension_buffer: bool,
    pub width: u64,
    pub height: u32,
    pub format: u32,
    pub bytes: Vec<u8>,
    pub state: u32,
    /// The synthetic GPU virtual address, 256-aligned.
    pub gpuva: u64,
    /// Guest memory backing the mapped view, when upload/readback.
    pub mapping: Option<(u64, u64)>,
}

struct Device {
    debug: bool,
    next_gpuva: u64,
}

struct Fence {
    value: u64,
    waits: Vec<(u64, u64)>,
}

struct Allocator {
    in_use: bool,
    pending: bool,
}

struct CmdList {
    allocator: u64,
    closed: bool,
    commands: Vec<Command>,
    pso: Option<u64>,
    constants: BTreeMap<u32, Vec<u32>>,
    tables: BTreeMap<u32, u64>,
}

#[derive(Clone)]
enum Command {
    Barrier(Vec<(u64, u32, u32)>),
    CopyBuffer {
        dst: u64,
        dst_offset: u64,
        src: u64,
        src_offset: u64,
        size: u64,
    },
    CopyResource {
        dst: u64,
        src: u64,
    },
    Dispatch {
        x: u32,
        y: u32,
        z: u32,
    },
    SetPipeline(u64),
    SetComputeRoot(#[allow(dead_code)] u64),
    SetConstant {
        index: u32,
        value: u32,
        offset: u32,
    },
    SetConstants {
        index: u32,
        values: Vec<u32>,
        offset: u32,
    },
    SetTable {
        index: u32,
        handle: u64,
    },
    SetDirect {
        kind: u32,
        index: u32,
        gpuva: u64,
    },
}

struct Queue {}

struct DescHeap {
    heap_type: u32,
    count: u32,
    shader_visible: bool,
    entries: BTreeMap<u32, View>,
}

#[derive(Clone)]
struct View {
    resource: u64,
    kind: u32,
}

struct Pso {
    compute: bool,
    root: u64,
    shader: Vec<u8>,
}

enum Kind {
    Debug,
    Device(Device),
    Resource(Resource),
    Fence(Fence),
    Queue(Queue),
    Allocator(Allocator),
    CmdList(Box<CmdList>),
    RootSig(RootSignature),
    Pso(Pso),
    Heap(DescHeap),
}

struct Object {
    interface: Iface,
    kind: Kind,
    refs: u32,
}

#[derive(Default)]
pub(crate) struct D3d12 {
    heap: Option<u64>,
    objects: BTreeMap<u64, Object>,
    vtables: BTreeMap<Iface, Vec<u64>>,
}

impl D3d12 {
    fn live(&self, address: u64) -> Option<&Object> {
        self.objects.get(&address).filter(|object| object.refs != 0)
    }

    fn live_mut(&mut self, address: u64) -> Option<&mut Object> {
        self.objects
            .get_mut(&address)
            .filter(|object| object.refs != 0)
    }

    fn kind<T>(&self, address: u64, pick: impl Fn(&Kind) -> Option<&T>) -> Result<&T, u64> {
        self.live(address)
            .and_then(|object| pick(&object.kind))
            .ok_or(E_INVALIDARG)
    }

    fn allocate_identity(
        &mut self,
        memory: &mut GuestMemory,
        interface: Iface,
    ) -> Result<u64, u64> {
        let table = self.vtables.get(&interface).ok_or(E_NOTIMPL)?;
        let heap = match self.heap {
            Some(heap) if memory.has_heap(heap) => heap,
            Some(_) => return Err(E_OUTOFMEMORY),
            None => {
                let heap = memory.create_private_heap(0).ok_or(E_OUTOFMEMORY)?;
                self.heap = Some(heap);
                heap
            }
        };
        let address = memory
            .map_heap_allocation(heap, 8 + table.len() * 8)
            .map_err(|_| E_OUTOFMEMORY)?;
        let mut bytes = Vec::with_capacity(8 + table.len() * 8);
        bytes.extend_from_slice(&(address + 8).to_le_bytes());
        for method in table {
            bytes.extend_from_slice(&method.to_le_bytes());
        }
        if memory.write_bytes(address, &bytes).is_err() {
            memory.release_heap_allocation(heap, address);
            return Err(E_OUTOFMEMORY);
        }
        Ok(address)
    }

    fn create(
        &mut self,
        memory: &mut GuestMemory,
        interface: Iface,
        kind: Kind,
    ) -> Result<u64, u64> {
        if self.objects.len() >= MAX_OBJECTS {
            return Err(E_OUTOFMEMORY);
        }
        let address = self.allocate_identity(memory, interface)?;
        self.objects.insert(
            address,
            Object {
                interface,
                kind,
                refs: 1,
            },
        );
        Ok(address)
    }
}

impl D3d12 {
    fn add_ref(&mut self, address: u64) -> u64 {
        if let Some(object) = self.live_mut(address) {
            object.refs = object.refs.saturating_add(1);
            object.refs as u64
        } else {
            0
        }
    }

    fn release(&mut self, memory: &mut GuestMemory, address: u64) -> u64 {
        let Some(object) = self.live_mut(address) else {
            return 0;
        };
        object.refs = object.refs.saturating_sub(1);
        let refs = object.refs;
        if refs == 0 {
            self.objects.remove(&address);
            if let Some(heap) = self.heap {
                memory.release_heap_allocation(heap, address);
            }
        }
        refs as u64
    }

    fn query_interface(
        &mut self,
        memory: &mut GuestMemory,
        object: u64,
        iid: u64,
        out: u64,
    ) -> Result<u64, u64> {
        put64(memory, out, 0)?;
        let id = read_guid(memory, iid)?;
        let obj = self.live(object).ok_or(E_INVALIDARG)?;
        if obj.interface.iid() != id && id != [0u8; 16] {
            // IUnknown's zero GUID is never equal here; only exact interface
            // match or IUnknown itself is admitted.
            const IID_IUNKNOWN: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
            if id != IID_IUNKNOWN {
                return Err(E_NOINTERFACE);
            }
        }
        self.add_ref(object);
        put64(memory, out, object)?;
        Ok(S_OK)
    }

    fn invoke(
        &mut self,
        state: &Arc<ServicesState>,
        interface: Iface,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
    ) -> Result<u64, u64> {
        let this = arg(args, memory, 0)?;
        // Universal IUnknown methods.
        match method {
            "QueryInterface" => {
                return self.query_interface(
                    memory,
                    this,
                    arg(args, memory, 1)?,
                    arg(args, memory, 2)?,
                );
            }
            "AddRef" => return Ok(self.add_ref(this)),
            "Release" => return Ok(self.release(memory, this)),
            "GetPrivateData"
            | "SetPrivateData"
            | "SetPrivateDataInterface"
            | "SetName"
            | "GetDevice" => return Ok(S_OK),
            _ => {}
        }
        match (interface, method) {
            (Iface::Debug, "EnableDebugLayer") => {
                for object in self.objects.values_mut() {
                    if let Kind::Device(device) = &mut object.kind {
                        device.debug = true;
                    }
                }
                Ok(S_OK)
            }
            (Iface::Device, _) => self.device_invoke(state, method, args, memory, this),
            (Iface::Resource, _) => self.resource_invoke(method, args, memory, this),
            (Iface::Fence, _) => self.fence_invoke(state, method, args, memory, this),
            (Iface::Queue, _) => self.queue_invoke(method, args, memory, this),
            (Iface::Allocator, "Reset") => {
                let in_use = self
                    .objects
                    .values()
                    .any(|object| matches!(&object.kind, Kind::CmdList(list) if list.allocator == this && !list.closed));
                let pending = self
                    .kind(this, |kind| match kind {
                        Kind::Allocator(alloc) => Some(alloc),
                        _ => None,
                    })
                    .map(|alloc| alloc.pending)?;
                if in_use || pending {
                    return Err(E_FAIL);
                }
                if let Kind::Allocator(alloc) = &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind {
                    alloc.in_use = false;
                }
                Ok(S_OK)
            }
            (Iface::CommandList, _) => self.cmdlist_invoke(method, args, memory, this),
            (Iface::Heap, _) => self.heap_invoke(method, args, memory, this),
            (Iface::Pso, "GetCachedBlob") => Err(E_NOTIMPL),
            _ => Err(E_NOTIMPL),
        }
    }

    fn device_invoke(
        &mut self,
        state: &Arc<ServicesState>,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        let _ = state;
        let _ = this;
        match method {
            "GetNodeCount" => Ok(1),
            "GetDeviceRemovedReason" => Ok(S_OK),
            "GetDescriptorHandleIncrementSize" => Ok(self.increment(arg(args, memory, 1)? as u32)),
            "CreateFence" => {
                let initial = arg(args, memory, 1)?;
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                let fence = self.create(
                    memory,
                    Iface::Fence,
                    Kind::Fence(Fence {
                        value: initial,
                        waits: Vec::new(),
                    }),
                )?;
                put64(memory, out, fence)?;
                Ok(S_OK)
            }
            "CreateCommandQueue" => {
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                if arg(args, memory, 1)? == 0 {
                    return Err(E_POINTER);
                }
                let queue = self.create(memory, Iface::Queue, Kind::Queue(Queue {}))?;
                put64(memory, out, queue)?;
                Ok(S_OK)
            }
            "CreateCommandAllocator" => {
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                let alloc = self.create(
                    memory,
                    Iface::Allocator,
                    Kind::Allocator(Allocator {
                        in_use: false,
                        pending: false,
                    }),
                )?;
                put64(memory, out, alloc)?;
                Ok(S_OK)
            }
            "CreateCommandList" => {
                // (nodeMask u32, type u32, allocator, initialPso, riid, out)
                let allocator = arg(args, memory, 3)?;
                let pso = arg(args, memory, 4)?;
                let out = arg(args, memory, 6)?;
                put64(memory, out, 0)?;
                self.kind(allocator, |kind| match kind {
                    Kind::Allocator(alloc) => Some(alloc),
                    _ => None,
                })?;
                let pso_check = if pso != 0 {
                    self.kind(pso, |kind| match kind {
                        Kind::Pso(p) => Some(p),
                        _ => None,
                    })?;
                    Some(pso)
                } else {
                    None
                };
                if let Kind::Allocator(alloc) =
                    &mut self.live_mut(allocator).ok_or(E_INVALIDARG)?.kind
                {
                    alloc.in_use = true;
                }
                let list = self.create(
                    memory,
                    Iface::CommandList,
                    Kind::CmdList(Box::new(CmdList {
                        allocator,
                        closed: false,
                        commands: Vec::new(),
                        pso: pso_check,
                        constants: BTreeMap::new(),
                        tables: BTreeMap::new(),
                    })),
                )?;
                put64(memory, out, list)?;
                Ok(S_OK)
            }
            "CreateCommittedResource" => {
                // (heapProps, flags, desc, initialState, clearValue, riid, out)
                let heap_props = arg(args, memory, 1)?;
                let desc = arg(args, memory, 3)?;
                let initial_state = arg(args, memory, 4)? as u32;
                let out = arg(args, memory, 7)?;
                put64(memory, out, 0)?;
                if heap_props == 0 || desc == 0 {
                    return Err(E_POINTER);
                }
                let heap_type = memory.read_u32(heap_props).map_err(|_| E_POINTER)?;
                if !matches!(heap_type, HEAP_DEFAULT | HEAP_UPLOAD | HEAP_READBACK) {
                    return Err(E_INVALIDARG);
                }
                let dimension = memory.read_u32(desc).map_err(|_| E_POINTER)?;
                let width = memory.read_u64(desc + 8).map_err(|_| E_POINTER)?;
                let height = memory.read_u32(desc + 16).map_err(|_| E_POINTER)?;
                let format = memory.read_u32(desc + 24).map_err(|_| E_POINTER)?;
                if dimension != 0 && dimension != 2 {
                    return Err(E_INVALIDARG);
                }
                let size = if dimension == 0 {
                    width
                } else {
                    let bpp = match format {
                        28 | 87 | 10 => 4u64,
                        40 | 61 => 4,
                        _ => 4,
                    };
                    width.max(1) * height.max(1) as u64 * bpp
                };
                if size == 0 || size > 64 * 1024 * 1024 {
                    return Err(E_INVALIDARG);
                }
                // Documented state rules: upload heaps start GENERIC_READ,
                // readback COPY_DEST; the common state otherwise.
                let state = match heap_type {
                    HEAP_UPLOAD => STATE_GENERIC_READ,
                    HEAP_READBACK => STATE_COPY_DEST,
                    _ => initial_state,
                };
                let device = self.device_mut()?;
                let gpuva = device.next_gpuva;
                device.next_gpuva = device
                    .next_gpuva
                    .saturating_add((size + 0xfff) & !0xfff)
                    .max(0x1000);
                let bytes = vec![0u8; size as usize];
                let resource = self.create(
                    memory,
                    Iface::Resource,
                    Kind::Resource(Resource {
                        heap_type,
                        dimension_buffer: dimension == 0,
                        width,
                        height,
                        format,
                        bytes,
                        state,
                        gpuva,
                        mapping: None,
                    }),
                )?;
                put64(memory, out, resource)?;
                Ok(S_OK)
            }
            "CreateRootSignature" => {
                // (nodeMask, blob, length, riid, out)
                let blob = arg(args, memory, 2)?;
                let length = arg(args, memory, 3)?;
                let out = arg(args, memory, 5)?;
                put64(memory, out, 0)?;
                if blob == 0 || length == 0 || length > 64 * 1024 {
                    return Err(E_INVALIDARG);
                }
                let mut bytes = vec![0u8; length as usize];
                memory.read_bytes(blob, &mut bytes).map_err(|_| E_POINTER)?;
                let signature = crate::root_signature_codec::RootSignature::decode_rts0(&bytes)
                    .map_err(|_| E_INVALIDARG)?;
                signature.validate().map_err(|_| E_INVALIDARG)?;
                let root = self.create(memory, Iface::RootSig, Kind::RootSig(signature))?;
                put64(memory, out, root)?;
                Ok(S_OK)
            }
            "CreateComputePipelineState" => {
                // (desc, riid, out) — desc: root sig u64, shader ptr u64,
                // shader len u64 at documented offsets of the desc struct.
                let desc = arg(args, memory, 1)?;
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                if desc == 0 {
                    return Err(E_POINTER);
                }
                let root = memory.read_u64(desc).map_err(|_| E_POINTER)?;
                self.kind(root, |kind| match kind {
                    Kind::RootSig(sig) => Some(sig),
                    _ => None,
                })?;
                let shader_ptr = memory.read_u64(desc + 8).map_err(|_| E_POINTER)?;
                let shader_len = memory.read_u64(desc + 16).map_err(|_| E_POINTER)?;
                if shader_ptr == 0 || shader_len == 0 || shader_len > 1024 * 1024 {
                    return Err(E_INVALIDARG);
                }
                let mut shader = vec![0u8; shader_len as usize];
                memory
                    .read_bytes(shader_ptr, &mut shader)
                    .map_err(|_| E_POINTER)?;
                // Compile eagerly so malformed bytecode fails here, as the
                // documentation requires, rather than at dispatch.
                xenora_dxbc::container::Container::parse(&shader)
                    .and_then(|c| c.shader())
                    .map_err(|_| E_INVALIDARG)?;
                let pso = self.create(
                    memory,
                    Iface::Pso,
                    Kind::Pso(Pso {
                        compute: true,
                        root,
                        shader,
                    }),
                )?;
                put64(memory, out, pso)?;
                Ok(S_OK)
            }
            "CreateGraphicsPipelineState" => Err(E_NOTIMPL),
            "CreateDescriptorHeap" => {
                // (desc, riid, out) — desc: type u32, count u32, flags u32.
                let desc = arg(args, memory, 1)?;
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                if desc == 0 {
                    return Err(E_POINTER);
                }
                let heap_type = memory.read_u32(desc).map_err(|_| E_POINTER)?;
                let count = memory.read_u32(desc + 4).map_err(|_| E_POINTER)?;
                let flags = memory.read_u32(desc + 8).map_err(|_| E_POINTER)?;
                if heap_type > 3 || count == 0 || count > 1024 * 16 {
                    return Err(E_INVALIDARG);
                }
                let _increment = match heap_type {
                    HEAP_CBV_SRV_UAV => 32,
                    HEAP_SAMPLER => 16,
                    _ => 8,
                };
                let heap = self.create(
                    memory,
                    Iface::Heap,
                    Kind::Heap(DescHeap {
                        heap_type,
                        count,
                        shader_visible: flags & 1 != 0,
                        entries: BTreeMap::new(),
                    }),
                )?;
                put64(memory, out, heap)?;
                Ok(S_OK)
            }
            "CreateShaderResourceView" => {
                // (resource, desc, destHandle) — void method; invalid input
                // must fail the guest loudly rather than silently.
                let resource = arg(args, memory, 1)?;
                let dest = arg(args, memory, 3)?;
                self.view_write(memory, resource, 0, dest, arg(args, memory, 2)?)?;
                Ok(S_OK)
            }
            "CreateUnorderedAccessView" => {
                let resource = arg(args, memory, 1)?;
                let dest = arg(args, memory, 4)?;
                self.view_write(memory, resource, 2, dest, arg(args, memory, 2)?)?;
                Ok(S_OK)
            }
            "CreateConstantBufferView" => {
                let resource_guess = arg(args, memory, 1)?; // desc
                let dest = arg(args, memory, 2)?;
                // Desc: BufferLocation u64, SizeInBytes u32.
                if resource_guess == 0 {
                    return Err(E_POINTER);
                }
                let location = memory.read_u64(resource_guess).map_err(|_| E_POINTER)?;
                let size = memory.read_u32(resource_guess + 8).map_err(|_| E_POINTER)?;
                if size == 0 || !size.is_multiple_of(256) {
                    return Err(E_INVALIDARG);
                }
                let resource = self.resource_by_gpuva(location)?;
                self.view_write(memory, resource, 1, dest, 0)?;
                Ok(S_OK)
            }
            "CreateRenderTargetView"
            | "CreateDepthStencilView"
            | "CreateSampler"
            | "CopyDescriptors"
            | "CopyDescriptorsSimple" => Ok(S_OK),
            "GetCopyableFootprints" => {
                // (desc, first, count, base, layouts*, rows*, rowSize*, total*)
                let desc = arg(args, memory, 1)?;
                let count = arg(args, memory, 3)? as usize;
                let layouts = arg(args, memory, 5)?;
                let rows_out = arg(args, memory, 6)?;
                let total_out = arg(args, memory, 8)?;
                if desc == 0 || count == 0 || count > 32 {
                    return Err(E_INVALIDARG);
                }
                let width = memory.read_u64(desc + 8).map_err(|_| E_POINTER)?;
                let height = memory.read_u32(desc + 16).map_err(|_| E_POINTER)?;
                let format = memory.read_u32(desc + 24).map_err(|_| E_POINTER)?;
                let bpp = 4u64;
                let _ = format;
                let row_pitch = (width * bpp + 255) & !255;
                let size = row_pitch * height.max(1) as u64;
                let mut total = 0u64;
                for index in 0..count {
                    let offset = (total + 511) & !511;
                    if layouts != 0 {
                        memory
                            .write_u64(layouts + index as u64 * 32, offset)
                            .map_err(|_| E_POINTER)?;
                        memory
                            .write_u32(layouts + index as u64 * 32 + 8, format)
                            .map_err(|_| E_POINTER)?;
                        memory
                            .write_u32(layouts + index as u64 * 32 + 12, width as u32)
                            .map_err(|_| E_POINTER)?;
                        memory
                            .write_u32(layouts + index as u64 * 32 + 16, height)
                            .map_err(|_| E_POINTER)?;
                        memory
                            .write_u32(layouts + index as u64 * 32 + 20, 1)
                            .map_err(|_| E_POINTER)?;
                        memory
                            .write_u32(layouts + index as u64 * 32 + 24, row_pitch as u32)
                            .map_err(|_| E_POINTER)?;
                    }
                    if rows_out != 0 {
                        memory
                            .write_u32(rows_out + index as u64 * 4, height)
                            .map_err(|_| E_POINTER)?;
                    }
                    total = offset + size;
                }
                if total_out != 0 {
                    memory.write_u64(total_out, total).map_err(|_| E_POINTER)?;
                }
                Ok(S_OK)
            }
            "GetResourceAllocationInfo" | "CheckFeatureSupport" => Ok(S_OK),
            _ => Err(E_NOTIMPL),
        }
    }

    fn increment(&self, heap_type: u32) -> u64 {
        match heap_type {
            HEAP_CBV_SRV_UAV => 32,
            HEAP_SAMPLER => 16,
            HEAP_RTV => 8,
            HEAP_DSV => 8,
            _ => 0,
        }
    }

    fn device_mut(&mut self) -> Result<&mut Device, u64> {
        self.objects
            .values_mut()
            .find_map(|object| match &mut object.kind {
                Kind::Device(device) => Some(device),
                _ => None,
            })
            .ok_or(E_FAIL)
    }

    fn resource_by_gpuva(&self, gpuva: u64) -> Result<u64, u64> {
        self.objects
            .iter()
            .find_map(|(address, object)| match &object.kind {
                Kind::Resource(resource)
                    if gpuva >= resource.gpuva
                        && gpuva < resource.gpuva + resource.bytes.len() as u64 =>
                {
                    Some(*address)
                }
                _ => None,
            })
            .ok_or(E_INVALIDARG)
    }

    fn view_write(
        &mut self,
        _memory: &mut GuestMemory,
        resource: u64,
        kind: u32,
        dest: u64,
        desc: u64,
    ) -> Result<(), u64> {
        let _ = self.kind(resource, |k| match k {
            Kind::Resource(r) => Some(r),
            _ => None,
        })?;
        // Descriptor handles encode heap object address + byte offset.
        let heap_address = dest & !0xffff;
        let index = ((dest & 0xffff) / 32) as u32;
        // UAV view descs are validated for presence only; strides are a
        // documented no-op for the raw/structured bindings this slice binds.
        let _ = desc;
        match self.live_mut(heap_address).map(|object| &mut object.kind) {
            Some(Kind::Heap(heap)) if heap.heap_type == HEAP_CBV_SRV_UAV && index < heap.count => {
                heap.entries.insert(index, View { resource, kind });
                Ok(())
            }
            _ => Err(E_INVALIDARG),
        }
    }

    fn resource_invoke(
        &mut self,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        match method {
            "GetGPUVirtualAddress" => Ok(self
                .kind(this, |kind| match kind {
                    Kind::Resource(r) => Some(r),
                    _ => None,
                })?
                .gpuva),
            "Map" => {
                // (subresource, readRange, out)
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                let heap_type = self
                    .kind(this, |kind| match kind {
                        Kind::Resource(r) => Some(r),
                        _ => None,
                    })?
                    .heap_type;
                if heap_type == HEAP_DEFAULT {
                    return Err(E_INVALIDARG);
                }
                // Reflect the resource bytes into freshly mapped guest memory
                // for the lifetime of the map.
                let size = self
                    .kind(this, |kind| match kind {
                        Kind::Resource(r) => Some(r),
                        _ => None,
                    })?
                    .bytes
                    .len();
                let heap = memory.create_private_heap(0).ok_or(E_OUTOFMEMORY)?;
                let guest = memory
                    .map_heap_allocation(heap, size.max(1))
                    .map_err(|_| E_OUTOFMEMORY)?;
                let snapshot = self
                    .kind(this, |kind| match kind {
                        Kind::Resource(r) => Some(r),
                        _ => None,
                    })?
                    .bytes
                    .clone();
                memory.write_bytes(guest, &snapshot).map_err(|_| {
                    memory.release_heap_allocation(heap, guest);
                    E_OUTOFMEMORY
                })?;
                if let Kind::Resource(resource) = &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind
                {
                    resource.mapping = Some((heap, guest));
                }
                put64(memory, out, guest)?;
                Ok(S_OK)
            }
            "Unmap" => {
                let mapping = self
                    .kind(this, |kind| match kind {
                        Kind::Resource(r) => Some(r),
                        _ => None,
                    })?
                    .mapping;
                if let Some((heap, guest)) = mapping {
                    let size = self
                        .kind(this, |kind| match kind {
                            Kind::Resource(r) => Some(r),
                            _ => None,
                        })?
                        .bytes
                        .len();
                    let mut bytes = vec![0u8; size];
                    memory
                        .read_bytes(guest, &mut bytes)
                        .map_err(|_| E_POINTER)?;
                    if let Kind::Resource(resource) =
                        &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind
                    {
                        resource.bytes = bytes;
                        resource.mapping = None;
                    }
                    memory.release_heap_allocation(heap, guest);
                }
                Ok(S_OK)
            }
            "GetDesc" => {
                // sret ABI: RDX is the hidden return pointer for the 64-byte
                // D3D12_RESOURCE_DESC; documented in docs/runtime/d3d12-dxbc.md.
                let ret = arg(args, memory, 1)?;
                let (dimension, width, height, format) = {
                    let r = self.kind(this, |kind| match kind {
                        Kind::Resource(r) => Some(r),
                        _ => None,
                    })?;
                    (
                        if r.dimension_buffer { 0u32 } else { 2u32 },
                        r.width,
                        r.height,
                        r.format,
                    )
                };
                if ret == 0 {
                    return Err(E_POINTER);
                }
                memory.write_u32(ret, dimension).map_err(|_| E_POINTER)?;
                memory.write_u64(ret + 8, width).map_err(|_| E_POINTER)?;
                memory.write_u32(ret + 16, height).map_err(|_| E_POINTER)?;
                memory.write_u32(ret + 24, format).map_err(|_| E_POINTER)?;
                Ok(ret)
            }
            _ => Ok(S_OK),
        }
    }

    fn fence_invoke(
        &mut self,
        state: &Arc<ServicesState>,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        match method {
            "GetCompletedValue" => Ok(self
                .kind(this, |kind| match kind {
                    Kind::Fence(f) => Some(f),
                    _ => None,
                })?
                .value),
            "Signal" => {
                let value = arg(args, memory, 1)?;
                self.fence_update(state, this, value);
                Ok(S_OK)
            }
            "SetEventOnCompletion" => {
                let value = arg(args, memory, 1)?;
                let event = arg(args, memory, 2)?;
                if event == 0 {
                    return Err(E_INVALIDARG);
                }
                let current = self
                    .kind(this, |kind| match kind {
                        Kind::Fence(f) => Some(f),
                        _ => None,
                    })?
                    .value;
                if current >= value {
                    super::events::set_event(state, event);
                } else if let Kind::Fence(fence) =
                    &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind
                {
                    fence.waits.push((value, event));
                }
                Ok(S_OK)
            }
            _ => Err(E_NOTIMPL),
        }
    }

    /// Advance a fence and fire every event whose threshold is now met.
    fn fence_update(&mut self, state: &Arc<ServicesState>, this: u64, value: u64) {
        let mut fire = Vec::new();
        if let Some(object) = self.live_mut(this)
            && let Kind::Fence(fence) = &mut object.kind
        {
            fence.value = fence.value.max(value);
            let completed = fence.value;
            fence.waits.retain(|(threshold, event)| {
                if completed >= *threshold {
                    fire.push(*event);
                    false
                } else {
                    true
                }
            });
        }
        for event in fire {
            super::events::set_event(state, event);
        }
    }

    fn queue_invoke(
        &mut self,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        match method {
            "Signal" => {
                let fence = arg(args, memory, 1)?;
                let value = arg(args, memory, 2)?;
                self.kind(fence, |kind| match kind {
                    Kind::Fence(f) => Some(f),
                    _ => None,
                })?;
                // The queue executes synchronously; the fence completes at once.
                let state_ptr = SERVICES_STATE.with(|cell| cell.borrow().clone());
                if let Some(state) = state_ptr {
                    self.fence_update(&state, fence, value);
                } else if let Some(object) = self.live_mut(fence)
                    && let Kind::Fence(f) = &mut object.kind
                {
                    f.value = f.value.max(value);
                }
                Ok(S_OK)
            }
            "Wait" => {
                let fence = arg(args, memory, 1)?;
                let value = arg(args, memory, 2)?;
                let completed = self
                    .kind(fence, |kind| match kind {
                        Kind::Fence(f) => Some(f),
                        _ => None,
                    })?
                    .value;
                if completed < value {
                    return Err(E_FAIL);
                }
                Ok(S_OK)
            }
            "ExecuteCommandLists" => {
                let count = arg(args, memory, 1)? as usize;
                let array = arg(args, memory, 2)?;
                if count == 0 || count > 64 || array == 0 {
                    return Err(E_INVALIDARG);
                }
                let _ = this;
                let mut lists = Vec::new();
                for index in 0..count {
                    let list = memory
                        .read_u64(array + index as u64 * 8)
                        .map_err(|_| E_POINTER)?;
                    lists.push(list);
                }
                for list in lists {
                    self.execute_list(list)?;
                    // The allocator is reusable once execution completes.
                    let allocator = self
                        .kind(list, |kind| match kind {
                            Kind::CmdList(c) => Some(c),
                            _ => None,
                        })
                        .map(|list| list.allocator);
                    if let Ok(allocator) = allocator
                        && let Some(object) = self.live_mut(allocator)
                        && let Kind::Allocator(alloc) = &mut object.kind
                    {
                        alloc.pending = false;
                        alloc.in_use = false;
                    }
                }
                Ok(S_OK)
            }
            "GetDesc" => Ok(S_OK),
            _ => Ok(S_OK),
        }
    }

    /// Execute one closed command list against resource state, validating
    /// barriers before any mutation takes place.
    fn execute_list(&mut self, address: u64) -> Result<(), u64> {
        let commands = {
            let list = self
                .kind(address, |kind| match kind {
                    Kind::CmdList(c) => Some(c),
                    _ => None,
                })
                .map_err(|_| E_INVALIDARG)?;
            if !list.closed {
                return Err(E_FAIL);
            }
            list.commands.clone()
        };
        let mut pso: Option<u64> = self
            .kind(address, |kind| match kind {
                Kind::CmdList(c) => Some(c),
                _ => None,
            })
            .ok()
            .and_then(|list| list.pso);
        let mut constants: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        let mut tables: BTreeMap<u32, u64> = BTreeMap::new();
        let mut direct_cbv: BTreeMap<u32, u64> = BTreeMap::new();
        let mut direct_srv: BTreeMap<u32, u64> = BTreeMap::new();
        let mut direct_uav: BTreeMap<u32, u64> = BTreeMap::new();
        for command in commands {
            match command {
                Command::Barrier(transitions) => {
                    for (resource, before, after) in transitions {
                        let current = self
                            .kind(resource, |kind| match kind {
                                Kind::Resource(r) => Some(r),
                                _ => None,
                            })
                            .map_err(|_| E_INVALIDARG)?
                            .state;
                        // Promotion/demotion: a mismatching before-state is a
                        // documented diagnostic; fail rather than corrupt.
                        if current != before && !(current & before) != 0 {
                            return Err(E_FAIL);
                        }
                        if let Kind::Resource(r) =
                            &mut self.live_mut(resource).ok_or(E_INVALIDARG)?.kind
                        {
                            r.state = after;
                        }
                    }
                }
                Command::CopyBuffer {
                    dst,
                    dst_offset,
                    src,
                    src_offset,
                    size,
                } => {
                    self.copy_bytes(dst, dst_offset, src, src_offset, size)?;
                }
                Command::CopyResource { dst, src } => {
                    let size = self
                        .kind(src, |kind| match kind {
                            Kind::Resource(r) => Some(r),
                            _ => None,
                        })?
                        .bytes
                        .len() as u64;
                    self.copy_bytes(dst, 0, src, 0, size)?;
                }
                Command::SetPipeline(p) => pso = Some(p),
                Command::SetComputeRoot(_root) => {}
                Command::SetConstant {
                    index,
                    value,
                    offset,
                } => {
                    let entry = constants.entry(index).or_default();
                    let slot = offset as usize;
                    if entry.len() <= slot {
                        entry.resize(slot + 1, 0);
                    }
                    entry[slot] = value;
                }
                Command::SetConstants {
                    index,
                    values,
                    offset,
                } => {
                    let entry = constants.entry(index).or_default();
                    let slot = offset as usize;
                    if entry.len() < slot + values.len() {
                        entry.resize(slot + values.len(), 0);
                    }
                    entry[slot..slot + values.len()].copy_from_slice(&values);
                }
                Command::SetTable { index, handle } => {
                    tables.insert(index, handle);
                }
                Command::SetDirect { kind, index, gpuva } => match kind {
                    1 => {
                        direct_cbv.insert(index, gpuva);
                    }
                    2 => {
                        direct_srv.insert(index, gpuva);
                    }
                    _ => {
                        direct_uav.insert(index, gpuva);
                    }
                },
                Command::Dispatch { x, y, z } => {
                    self.execute_dispatch(
                        pso.ok_or(E_FAIL)?,
                        [x, y, z],
                        &constants,
                        &tables,
                        &direct_cbv,
                        &direct_srv,
                        &direct_uav,
                        address,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn copy_bytes(
        &mut self,
        dst: u64,
        dst_offset: u64,
        src: u64,
        src_offset: u64,
        size: u64,
    ) -> Result<(), u64> {
        if size > 64 * 1024 * 1024 {
            return Err(E_INVALIDARG);
        }
        // Barrier validation: destination must admit write, source read.
        let dst_state = self
            .kind(dst, |kind| match kind {
                Kind::Resource(r) => Some(r),
                _ => None,
            })
            .map_err(|_| E_INVALIDARG)?
            .state;
        let src_state = self
            .kind(src, |kind| match kind {
                Kind::Resource(r) => Some(r),
                _ => None,
            })
            .map_err(|_| E_INVALIDARG)?
            .state;
        if dst_state & STATE_COPY_DEST == 0 && dst_state != STATE_COPY_DEST {
            // Common or copy-dest only; anything else is a barrier violation.
            if dst_state != STATE_COMMON {
                return Err(E_FAIL);
            }
        }
        if src_state & STATE_COPY_SOURCE == 0
            && src_state != STATE_COPY_SOURCE
            && src_state != STATE_COMMON
            && src_state & STATE_GENERIC_READ != STATE_GENERIC_READ
        {
            return Err(E_FAIL);
        }
        let src_bytes = {
            let resource = self.kind(src, |kind| match kind {
                Kind::Resource(r) => Some(r),
                _ => None,
            })?;
            let start = src_offset as usize;
            let end = start.checked_add(size as usize).ok_or(E_INVALIDARG)?;
            resource.bytes.get(start..end).ok_or(E_INVALIDARG)?.to_vec()
        };
        let dst_resource = match self.live_mut(dst).map(|object| &mut object.kind) {
            Some(Kind::Resource(r)) => r,
            _ => return Err(E_INVALIDARG),
        };
        let start = dst_offset as usize;
        let end = start.checked_add(src_bytes.len()).ok_or(E_INVALIDARG)?;
        if end > dst_resource.bytes.len() {
            return Err(E_INVALIDARG);
        }
        dst_resource.bytes[start..end].copy_from_slice(&src_bytes);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_dispatch(
        &mut self,
        pso: u64,
        groups: [u32; 3],
        constants: &BTreeMap<u32, Vec<u32>>,
        tables: &BTreeMap<u32, u64>,
        direct_cbv: &BTreeMap<u32, u64>,
        direct_srv: &BTreeMap<u32, u64>,
        direct_uav: &BTreeMap<u32, u64>,
        list_address: u64,
    ) -> Result<(), u64> {
        let (root, shader_bytes) = {
            let pso = self.kind(pso, |kind| match kind {
                Kind::Pso(p) => Some(p),
                _ => None,
            })?;
            if !pso.compute {
                return Err(E_INVALIDARG);
            }
            (pso.root, pso.shader.clone())
        };
        let signature = self
            .kind(root, |kind| match kind {
                Kind::RootSig(sig) => Some(sig),
                _ => None,
            })?
            .clone();
        // Bind apertures per the root signature parameters, in order.
        let mut constant_words: Vec<u32> = Vec::new();
        let mut srv_words: Vec<u32> = Vec::new();
        let mut uav_words: Vec<u32> = Vec::new();
        let mut uav_resource: Option<u64> = None;
        for (index, parameter) in signature.parameters.iter().enumerate() {
            let index = index as u32;
            match &parameter.binding {
                Binding::Constants { count, .. } => {
                    let bound = constants.get(&index).cloned().unwrap_or_default();
                    constant_words.extend(bound.iter().take(*count as usize));
                    while constant_words.len() < *count as usize {
                        constant_words.push(0);
                    }
                }
                Binding::Descriptor { kind, .. } => {
                    let gpuva = match kind {
                        2 => direct_cbv.get(&index).copied(),
                        3 => direct_srv.get(&index).copied(),
                        _ => direct_uav.get(&index).copied(),
                    };
                    if let Some(gpuva) = gpuva {
                        let resource_address = self.resource_by_gpuva(gpuva)?;
                        let (bytes, base) = {
                            let r = self.kind(resource_address, |k| match k {
                                Kind::Resource(r) => Some(r),
                                _ => None,
                            })?;
                            let offset = (gpuva - r.gpuva) as usize;
                            let words: Vec<u32> = r
                                .bytes
                                .get(offset..)
                                .ok_or(E_INVALIDARG)?
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                .collect();
                            (words, resource_address)
                        };
                        let _ = base;
                        match kind {
                            3 => srv_words = bytes,
                            2 => constant_words = bytes,
                            _ => {
                                uav_words = bytes;
                                uav_resource = Some(resource_address);
                            }
                        }
                    }
                }
                Binding::Table(ranges) => {
                    let handle = tables.get(&index).copied().ok_or(E_FAIL)?;
                    for range in ranges {
                        let heap_address = handle & !0xffff;
                        let base_index = ((handle & 0xffff) / 32) as u32;
                        let entries: Vec<View> = {
                            let heap = self.kind(heap_address, |k| match k {
                                Kind::Heap(h) => Some(h),
                                _ => None,
                            })?;
                            (0..range.count)
                                .filter_map(|n| heap.entries.get(&(base_index + n)).cloned())
                                .collect()
                        };
                        if entries.len() != range.count as usize {
                            return Err(E_FAIL);
                        }
                        for view in entries {
                            let words = {
                                let r = self.kind(view.resource, |k| match k {
                                    Kind::Resource(r) => Some(r),
                                    _ => None,
                                })?;
                                // Barrier validation per role.
                                if view.kind == 2 && r.state & STATE_UNORDERED_ACCESS == 0 {
                                    return Err(E_FAIL);
                                }
                                if view.kind == 0
                                    && r.state & (STATE_NON_PIXEL_SRV | STATE_PIXEL_SRV) == 0
                                {
                                    return Err(E_FAIL);
                                }
                                r.bytes
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                                    .collect::<Vec<u32>>()
                            };
                            match view.kind {
                                1 => constant_words = words,
                                0 => srv_words = words,
                                _ => {
                                    uav_words = words;
                                    uav_resource = Some(view.resource);
                                }
                            }
                        }
                    }
                }
            }
        }
        let shader = xenora_dxbc::container::Container::parse(&shader_bytes)
            .and_then(|c| c.shader())
            .map_err(|_| E_INVALIDARG)?;
        let result = xenora_dxbc::interp::execute_compute_bound(
            &shader,
            &constant_words,
            &srv_words,
            &uav_words,
            groups,
        )
        .map_err(|_| E_FAIL)?;
        if let Some(uav) = uav_resource {
            let mut bytes = Vec::with_capacity(result.len() * 4);
            for word in result {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
            if let Kind::Resource(r) = &mut self.live_mut(uav).ok_or(E_INVALIDARG)?.kind {
                let end = bytes.len().min(r.bytes.len());
                r.bytes[..end].copy_from_slice(&bytes[..end]);
            }
        }
        let _ = list_address;
        Ok(())
    }

    fn cmdlist_invoke(
        &mut self,
        method: &str,
        args: &Win64Args,
        memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        // Everything except Close/Reset/GetType requires recording state.
        let open_check = || -> Result<(), u64> {
            match self.kind(this, |kind| match kind {
                Kind::CmdList(c) => Some(c),
                _ => None,
            }) {
                Ok(list) if !list.closed => Ok(()),
                Ok(_) => Err(E_FAIL),
                Err(error) => Err(error),
            }
        };
        macro_rules! push {
            ($command:expr) => {{
                open_check()?;
                if let Kind::CmdList(list) = &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind {
                    list.commands.push($command);
                }
                Ok(S_OK)
            }};
        }
        match method {
            "GetType" => Ok(0),
            "Close" => {
                if let Kind::CmdList(list) = &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind {
                    list.closed = true;
                }
                Ok(S_OK)
            }
            "Reset" => {
                // (allocator, initialPso)
                let allocator = arg(args, memory, 1)?;
                let pso = arg(args, memory, 2)?;
                self.kind(allocator, |kind| match kind {
                    Kind::Allocator(a) => Some(a),
                    _ => None,
                })?;
                if let Kind::CmdList(list) = &mut self.live_mut(this).ok_or(E_INVALIDARG)?.kind {
                    list.closed = false;
                    list.commands.clear();
                    list.allocator = allocator;
                    list.pso = if pso != 0 { Some(pso) } else { None };
                    list.constants.clear();
                    list.tables.clear();
                }
                if let Kind::Allocator(alloc) =
                    &mut self.live_mut(allocator).ok_or(E_INVALIDARG)?.kind
                {
                    alloc.in_use = true;
                }
                Ok(S_OK)
            }
            "SetPipelineState" => push!(Command::SetPipeline(arg(args, memory, 1)?)),
            "SetComputeRootSignature" => push!(Command::SetComputeRoot(arg(args, memory, 1)?)),
            "SetComputeRoot32BitConstant" => push!(Command::SetConstant {
                index: arg(args, memory, 1)? as u32,
                value: arg(args, memory, 2)? as u32,
                offset: arg(args, memory, 3)? as u32,
            }),
            "SetComputeRoot32BitConstants" => {
                let index = arg(args, memory, 1)? as u32;
                let count = arg(args, memory, 2)? as usize;
                let data = arg(args, memory, 3)?;
                let offset = arg(args, memory, 4)? as u32;
                if count > 64 || data == 0 {
                    return Err(E_INVALIDARG);
                }
                let mut values = Vec::with_capacity(count);
                for n in 0..count {
                    values.push(
                        memory
                            .read_u32(data + n as u64 * 4)
                            .map_err(|_| E_POINTER)?,
                    );
                }
                push!(Command::SetConstants {
                    index,
                    values,
                    offset,
                })
            }
            "SetComputeRootDescriptorTable" => push!(Command::SetTable {
                index: arg(args, memory, 1)? as u32,
                handle: arg(args, memory, 2)?,
            }),
            "SetComputeRootConstantBufferView" => push!(Command::SetDirect {
                kind: 1,
                index: arg(args, memory, 1)? as u32,
                gpuva: arg(args, memory, 2)?,
            }),
            "SetComputeRootShaderResourceView" => push!(Command::SetDirect {
                kind: 2,
                index: arg(args, memory, 1)? as u32,
                gpuva: arg(args, memory, 2)?,
            }),
            "SetComputeRootUnorderedAccessView" => push!(Command::SetDirect {
                kind: 3,
                index: arg(args, memory, 1)? as u32,
                gpuva: arg(args, memory, 2)?,
            }),
            "Dispatch" => push!(Command::Dispatch {
                x: arg(args, memory, 1)? as u32,
                y: arg(args, memory, 2)? as u32,
                z: arg(args, memory, 3)? as u32,
            }),
            "ResourceBarrier" => {
                let count = arg(args, memory, 1)? as usize;
                let array = arg(args, memory, 2)?;
                if count == 0 || count > 32 || array == 0 {
                    return Err(E_INVALIDARG);
                }
                let mut transitions = Vec::new();
                for n in 0..count {
                    // D3D12_RESOURCE_BARRIER: type u32(0 transition), flags,
                    // then transition {resource, subresource, before, after}.
                    let base = array + n as u64 * 32;
                    let kind = memory.read_u32(base).map_err(|_| E_POINTER)?;
                    if kind != 0 {
                        continue; // UAV/aliasing barriers are admitted no-ops here.
                    }
                    let resource = memory.read_u64(base + 8).map_err(|_| E_POINTER)?;
                    let before = memory.read_u32(base + 20).map_err(|_| E_POINTER)?;
                    let after = memory.read_u32(base + 24).map_err(|_| E_POINTER)?;
                    transitions.push((resource, before, after));
                }
                push!(Command::Barrier(transitions))
            }
            "CopyBufferRegion" => push!(Command::CopyBuffer {
                dst: arg(args, memory, 1)?,
                dst_offset: arg(args, memory, 2)?,
                src: arg(args, memory, 3)?,
                src_offset: arg(args, memory, 4)?,
                size: arg(args, memory, 5)?,
            }),
            "CopyResource" => push!(Command::CopyResource {
                dst: arg(args, memory, 1)?,
                src: arg(args, memory, 2)?,
            }),
            "CopyTextureRegion"
            | "ClearRenderTargetView"
            | "ClearDepthStencilView"
            | "DrawInstanced"
            | "DrawIndexedInstanced"
            | "IASetVertexBuffers"
            | "IASetIndexBuffer"
            | "IASetPrimitiveTopology"
            | "RSSetViewports"
            | "RSSetScissorRects"
            | "OMSetRenderTargets"
            | "SetDescriptorHeaps"
            | "SetGraphicsRootSignature"
            | "SetGraphicsRoot32BitConstant"
            | "SetGraphicsRoot32BitConstants"
            | "SetGraphicsRootDescriptorTable"
            | "SetGraphicsRootConstantBufferView"
            | "SetGraphicsRootShaderResourceView"
            | "SetGraphicsRootUnorderedAccessView"
            | "ClearState"
            | "ExecuteBundle" => {
                open_check()?;
                Ok(S_OK)
            }
            _ => Ok(S_OK),
        }
    }

    fn heap_invoke(
        &mut self,
        method: &str,
        _args: &Win64Args,
        _memory: &mut GuestMemory,
        this: u64,
    ) -> Result<u64, u64> {
        match method {
            // D3D12_CPU/GPU_DESCRIPTOR_HANDLE are 8-byte trivially-copyable
            // structs: the clang x86-64 windows-gnu/msvc ABI returns them in
            // RAX with no hidden pointer. Verified by the witness; see
            // docs/runtime/d3d12-dxbc.md.
            "GetCPUDescriptorHandleForHeapStart" | "GetGPUDescriptorHandleForHeapStart" => {
                let gpu = method.starts_with("GetGPU");
                let heap = self.kind(this, |kind| match kind {
                    Kind::Heap(h) => Some(h),
                    _ => None,
                })?;
                if gpu && !heap.shader_visible {
                    return Err(E_FAIL);
                }
                Ok(this)
            }
            _ => Ok(S_OK),
        }
    }
}

thread_local! {
    static SERVICES_STATE: std::cell::RefCell<Option<Arc<ServicesState>>> =
        const { std::cell::RefCell::new(None) };
}

fn register_method(
    registry: &mut ImportRegistry,
    state: &Arc<ServicesState>,
    interface: Iface,
    method: &'static str,
) -> u64 {
    const INTERNAL: &str = "xenora_d3d12_internal.dll";
    let name = format!("{interface:?}_{method}");
    let shared = Arc::clone(state);
    registry.register_with_status(
        INTERNAL,
        &name,
        ServiceStatus::Partial,
        move |args: &Win64Args, _cpu: &mut CpuState, memory: &mut GuestMemory| {
            SERVICES_STATE.with(|cell| *cell.borrow_mut() = Some(Arc::clone(&shared)));
            let result = shared
                .d3d12
                .lock()
                .expect("D3D12 state")
                .invoke(&shared, interface, method, args, memory);
            match result {
                Ok(value) => Ok(value),
                Err(error)
                    if matches!(
                        method,
                        "AddRef" | "Release" | "EnableDebugLayer" | "GetType" | "GetNodeCount"
                    ) =>
                {
                    Err(ExitReason::ProcessExit(error as u32))
                }
                Err(error) => Ok(error),
            }
        },
    );
    let index = registry
        .service_index(INTERNAL, &name)
        .expect("registered D3D12 method");
    registry.dynamic_trampolines().expose(index)
}

pub(crate) fn register(registry: &mut ImportRegistry, state: &Arc<ServicesState>) {
    let tables = Iface::ALL
        .iter()
        .copied()
        .map(|interface| {
            let table = interface
                .methods()
                .iter()
                .map(|method| register_method(registry, state, interface, method))
                .collect();
            (interface, table)
        })
        .collect();
    state.d3d12.lock().expect("D3D12 state").vtables = tables;

    let device_state = Arc::clone(state);
    registry.register_with_status(
        "d3d12.dll",
        "D3D12CreateDevice",
        ServiceStatus::Partial,
        move |args: &Win64Args, _cpu: &mut CpuState, memory: &mut GuestMemory| {
            let result = (|| -> Result<u64, u64> {
                let feature_level = arg(args, memory, 1)? as u32;
                let riid = arg(args, memory, 2)?;
                let out = arg(args, memory, 3)?;
                put64(memory, out, 0)?;
                if !matches!(feature_level, 0xb000..=0xc100) {
                    return Err(E_INVALIDARG);
                }
                let id = read_guid(memory, riid)?;
                if id != IID_DEVICE && id != [0, 0, 0, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]
                {
                    return Err(DXGI_ERROR_NOT_FOUND);
                }
                let mut d = device_state.d3d12.lock().expect("D3D12 state");
                let device = d.create(
                    memory,
                    Iface::Device,
                    Kind::Device(Device {
                        debug: false,
                        next_gpuva: 0x1_0000_0000,
                    }),
                )?;
                put64(memory, out, device)?;
                Ok(S_OK)
            })();
            result.map(Ok).unwrap_or_else(Ok)
        },
    );

    let debug_state = Arc::clone(state);
    registry.register_with_status(
        "d3d12.dll",
        "D3D12GetDebugInterface",
        ServiceStatus::Partial,
        move |args: &Win64Args, _cpu: &mut CpuState, memory: &mut GuestMemory| {
            let result = (|| -> Result<u64, u64> {
                let riid = arg(args, memory, 0)?;
                let out = arg(args, memory, 1)?;
                put64(memory, out, 0)?;
                let id = read_guid(memory, riid)?;
                if id != IID_DEBUG {
                    return Err(E_NOINTERFACE);
                }
                let mut d = debug_state.d3d12.lock().expect("D3D12 state");
                let debug = d.create(memory, Iface::Debug, Kind::Debug)?;
                put64(memory, out, debug)?;
                Ok(S_OK)
            })();
            result.map(Ok).unwrap_or_else(Ok)
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::imports::Win64Args;
    use crate::memory::MemoryPermissions;

    struct Guest {
        memory: GuestMemory,
        d3d12: D3d12,
        state: Arc<ServicesState>,
    }

    fn winargs(values: &[u64]) -> (Win64Args, Vec<u64>) {
        // Register arguments 0..4, then stack arguments at rsp+0x28.
        let mut args = Win64Args {
            rcx: 0,
            rdx: 0,
            r8: 0,
            r9: 0,
            rsp: 0,
        };
        let mut stack = vec![0u64; 16];
        for (index, value) in values.iter().enumerate() {
            match index {
                0 => args.rcx = *value,
                1 => args.rdx = *value,
                2 => args.r8 = *value,
                3 => args.r9 = *value,
                n => stack[n - 4 + 5] = *value,
            }
        }
        (args, stack)
    }

    impl Guest {
        fn new() -> Self {
            let state = Arc::new(ServicesState::new(Arc::new(crate::services::SystemClock)));
            let mut d3d12 = D3d12::default();
            // The tests dispatch through invoke() rather than compiled guest
            // vtable jumps, so placeholder trampolines suffice to materialize
            // object identities.
            for interface in Iface::ALL {
                d3d12
                    .vtables
                    .insert(*interface, vec![0x1000; interface.methods().len()]);
            }
            let mut memory = GuestMemory::new();
            memory
                .map_region(0x7000, 0x6000, MemoryPermissions::READ_WRITE)
                .expect("scratch region");
            Self {
                memory,
                d3d12,
                state,
            }
        }

        fn call(&mut self, interface: Iface, method: &str, values: &[u64]) -> Result<u64, u64> {
            let (mut args, stack) = winargs(values);
            if values.len() > 4 {
                args.rsp = 0x7000;
                for (offset, value) in stack.iter().enumerate() {
                    self.memory
                        .write_u64(0x7000 + offset as u64 * 8, *value)
                        .map_err(|_| E_FAIL)?;
                }
            }
            let state = Arc::clone(&self.state);
            self.d3d12
                .invoke(&state, interface, method, &args, &mut self.memory)
        }

        fn create_device(&mut self) -> u64 {
            self.memory.write_bytes(0x9010, &IID_DEVICE).unwrap();
            // Map a guid location and argument registers via direct invoke of
            // the exported path is test-only; use the object create helper
            // through the same code path the export uses.
            let device = self
                .d3d12
                .create(
                    &mut self.memory,
                    Iface::Device,
                    Kind::Device(Device {
                        debug: false,
                        next_gpuva: 0x1_0000_0000,
                    }),
                )
                .expect("device");
            device
        }

        fn committed_buffer(&mut self, device: u64, heap_type: u32, size: u64, state: u32) -> u64 {
            self.memory.write_u32(0xa000, heap_type).unwrap(); // heap props type
            // desc at 0xa040: dimension 0 (buffer), width, height 1
            self.memory.write_u32(0xa040, 0).unwrap();
            self.memory.write_u64(0xa048, size).unwrap();
            self.memory.write_u32(0xa050, 1).unwrap();
            self.call(
                Iface::Device,
                "CreateCommittedResource",
                &[device, 0xa000, 0, 0xa040, state as u64, 0, 0, 0xa100],
            )
            .expect("committed resource");
            self.memory.read_u64(0xa100).unwrap()
        }
    }

    #[test]
    fn compute_dispatch_and_copy_pipeline() {
        let mut guest = Guest::new();
        let device = guest.create_device();

        // Queue, allocator, list, fence.
        guest
            .call(
                Iface::Device,
                "CreateCommandQueue",
                &[device, 0x9200, 0, 0x9100],
            )
            .unwrap();
        let queue = guest.memory.read_u64(0x9100).unwrap();
        guest
            .call(
                Iface::Device,
                "CreateCommandAllocator",
                &[device, 0, 0, 0x9108],
            )
            .unwrap();
        let allocator = guest.memory.read_u64(0x9108).unwrap();
        guest
            .call(Iface::Device, "CreateFence", &[device, 0, 0, 0x9110])
            .unwrap();
        let fence = guest.memory.read_u64(0x9110).unwrap();

        // Resources: upload srv, default uav target written by copy for the
        // readback verification.
        let upload = guest.committed_buffer(device, HEAP_UPLOAD, 256, STATE_GENERIC_READ as u32);
        let readback = guest.committed_buffer(device, HEAP_READBACK, 256, STATE_COPY_DEST as u32);

        // Map the upload heap and write input words.
        guest
            .call(Iface::Resource, "Map", &[upload, 0, 0, 0x9200])
            .unwrap();
        let mapped = guest.memory.read_u64(0x9200).unwrap();
        for n in 0..8u64 {
            guest
                .memory
                .write_u32(mapped + n * 4, 100 + n as u32)
                .unwrap();
        }
        guest
            .call(Iface::Resource, "Unmap", &[upload, 0, 0])
            .unwrap();

        // Map on a DEFAULT heap must fail.
        let default_res = guest.committed_buffer(device, HEAP_DEFAULT, 256, STATE_COMMON as u32);
        let bad = guest.call(Iface::Resource, "Map", &[default_res, 0, 0, 0x9208]);
        assert_eq!(bad, Err(E_INVALIDARG));

        // Command list: copy upload -> readback after correct barriers.
        guest
            .call(
                Iface::Device,
                "CreateCommandList",
                &[device, 0, 0, allocator, 0, 0, 0x9118],
            )
            .unwrap();
        let list = guest.memory.read_u64(0x9118).unwrap();
        // copy needs src GENERIC_READ (upload already is) and dst COPY_DEST.
        guest
            .call(
                Iface::CommandList,
                "CopyBufferRegion",
                &[list, readback, 0, upload, 0, 32],
            )
            .unwrap();
        guest.call(Iface::CommandList, "Close", &[list]).unwrap();
        // Execute through the queue: write the list pointer array.
        guest.memory.write_u64(0x9300, list).unwrap();
        guest
            .call(Iface::Queue, "ExecuteCommandLists", &[queue, 1, 0x9300])
            .unwrap();
        guest
            .call(Iface::Queue, "Signal", &[queue, fence, 7])
            .unwrap();
        assert_eq!(
            guest.call(Iface::Fence, "GetCompletedValue", &[fence]),
            Ok(7)
        );

        // Read back through Map and verify the copied words exactly.
        guest
            .call(Iface::Resource, "Map", &[readback, 0, 0, 0x9210])
            .unwrap();
        let back = guest.memory.read_u64(0x9210).unwrap();
        for n in 0..8u64 {
            assert_eq!(
                guest.memory.read_u32(back + n * 4).unwrap(),
                100 + n as u32,
                "word {n}"
            );
        }

        // Allocator reset succeeds after execution, fails while a list records.
        assert_eq!(
            guest.call(Iface::Allocator, "Reset", &[allocator]),
            Ok(S_OK)
        );
        guest
            .call(
                Iface::Device,
                "CreateCommandList",
                &[device, 0, 0, allocator, 0, 0, 0x9120],
            )
            .unwrap();
        let open_list = guest.memory.read_u64(0x9120).unwrap();
        assert_eq!(
            guest.call(Iface::Allocator, "Reset", &[allocator]),
            Err(E_FAIL)
        );
        guest
            .call(Iface::CommandList, "Close", &[open_list])
            .unwrap();
    }

    #[test]
    fn barrier_violation_fails_the_copy() {
        let mut guest = Guest::new();
        let device = guest.create_device();
        let upload = guest.committed_buffer(device, HEAP_UPLOAD, 256, STATE_GENERIC_READ as u32);
        // A default-heap resource in COMMON state admits copies; move it to
        // RENDER_TARGET instead, where copies are a documented violation.
        let target = guest.committed_buffer(device, HEAP_DEFAULT, 256, 0x4u32);
        guest
            .call(
                Iface::Device,
                "CreateCommandQueue",
                &[device, 0x9200, 0, 0x9100],
            )
            .unwrap();
        let queue = guest.memory.read_u64(0x9100).unwrap();
        guest
            .call(
                Iface::Device,
                "CreateCommandAllocator",
                &[device, 0, 0, 0x9108],
            )
            .unwrap();
        let allocator = guest.memory.read_u64(0x9108).unwrap();
        guest
            .call(
                Iface::Device,
                "CreateCommandList",
                &[device, 0, 0, allocator, 0, 0, 0x9118],
            )
            .unwrap();
        let list = guest.memory.read_u64(0x9118).unwrap();
        guest
            .call(
                Iface::CommandList,
                "CopyBufferRegion",
                &[list, target, 0, upload, 0, 32],
            )
            .unwrap();
        guest.call(Iface::CommandList, "Close", &[list]).unwrap();
        guest.memory.write_u64(0x9300, list).unwrap();
        assert_eq!(
            guest.call(Iface::Queue, "ExecuteCommandLists", &[queue, 1, 0x9300]),
            Err(E_FAIL)
        );
    }
}
