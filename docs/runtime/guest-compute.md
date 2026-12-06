# Guest compute dispatch

The synthetic Win64 exports in `xenora_graphics.dll` execute a bounded
gfx1030 integer compute subset. A guest creates compute pipelines and
buffer views, records dispatches on existing graphics command lists and
queues, and reads back the resulting unordered-access buffer contents.
The software reference independently decodes the original bytes. Native
execution compiles those bytes to Metal Shading Language (MSL) and
dispatches real Metal threadgroups. This interface belongs to Xenora.
Game execution remains unsupported, and Xbox/Direct3D ABI compatibility
is unverified.

## Operations

All arguments use the Win64 calling convention. Handles and addresses are
u64, counts and flags are u32, and the return is a 32-bit HRESULT. Device,
command queue, allocator, list, resource, descriptor heap and fence handles
share the ordinary graphics context. The additional root signature and
pipeline handles belong to that same device.

| Export | Arguments | Effect |
| --- | --- | --- |
| `XenoraCreateComputeRootSignature` | device, outHandle | Creates one fixed nine-slot descriptor table. |
| `XenoraCreateComputePipelineState` | device, root, desc, outHandle | Copies and validates original gfx1030 code from the descriptor. |
| `XenoraCreateComputeBuffer` | device, initialData, byteLength, state, outHandle | Creates a host-owned buffer in the graphics resource table, initialized from the guest range or with zeros if initialData is null. |
| `XenoraCreateConstantBufferViewFromDesc` | device, heap, slot, resource, desc | Creates a constant buffer view (CBV). |
| `XenoraCreateBufferShaderResourceViewFromDesc` | device, heap, slot, resource, desc | Creates a read-only shader resource view (SRV). |
| `XenoraCreateUnorderedAccessViewFromDesc` | device, heap, slot, resource, desc | Creates an unordered access view (UAV). |
| `XenoraSetComputeRootSignature` | list, root | Records the root signature and clears the previous compute table when the root changes. |
| `XenoraSetComputePipelineState` | list, pipeline | Records the translated compute pipeline. |
| `XenoraSetComputeRootDescriptorTable` | list, parameter, heap, baseSlot | Selects parameter zero in the currently bound CBV/SRV/UAV heap. |
| `XenoraDispatch` | list, groupCountX, groupCountY, groupCountZ | Records a three-dimensional grid of complete threadgroups. |
| `XenoraDestroyComputePipelineState` | pipeline | Destroys a pipeline after lists retaining it are destroyed. |
| `XenoraDestroyComputeRootSignature` | root | Destroys an unreferenced root signature. |
| `XenoraDestroyDescriptorHeap` | heap | Destroys an unreferenced existing descriptor heap. |

Create the queue, allocator and list through the existing exports with
type 2 (compute) or type 0 (direct). Record `XenoraSetDescriptorHeaps`, then
the compute root, pipeline, table and dispatches. Close and submit through
`XenoraCloseCommandList` and `XenoraExecuteCommandLists`. All dispatches are
synchronous. Existing `XenoraQueueSignal`, `XenoraGetFenceCompletedValue`
and `XenoraFrameWaitFence` work with the same timeline fence objects.
`XenoraReadbackResource` copies a checked prefix of a buffer into guest
memory. Existing resource/list/allocator/queue/device destruction applies.

Compute lists are separate from rendering command sequences. Direct queues
can submit compute lists. A compute queue cannot submit graphics frame
plans, and a compute submission refuses a direct queue with pending frame
work. On the host side, compute lists also admit checked resource-state
transitions and copies between compute buffers, with the same transactional
publication.

HRESULTs include S_OK (0), E_INVALIDARG (0x80070057) for invalid counts,
parameters, views, handles or refused pipeline compilation, and
E_ACCESSDENIED (0x80070005) for lifetime violations. Submission-time
validation or backend failure uses the existing execute service's
error mapping, including E_FAIL (0x80004005) for invalid binding state,
missing native adapter or checked execution failure. Creation rolls back an object if
publishing its handle fails. A refused compute list publishes no staged
buffer bytes or resource states.

### Descriptors and buffers

Pipeline descriptor, 16 little-endian bytes:

| Offset | Type | Value |
| --- | --- | --- |
| 0 | u64 | Guest address of gfx1030 code (4–1024 bytes, multiple of 4). |
| 8 | u32 | Code byte length. |
| 12 | u32 | Threadgroup width, 32–256 threads in multiples of 32. |

Buffer-view descriptor, 16 little-endian bytes:

| Offset | Type | Value |
| --- | --- | --- |
| 0 | u64 | Byte offset into the buffer, multiple of 4. |
| 8 | u64 | Nonzero byte length, multiple of 4, within buffer extent. |

A CBV/SRV/UAV heap table contains nine consecutive slots beginning at
`baseSlot`. A pipeline requires the views it references, in the following
order. Unused slots may be empty.

| Relative slot | Register | Required resource state |
| --- | --- | --- |
| 0 | b0 | 0x1 (vertex and constant buffer) |
| 1–4 | t0–t3 | 0x40 (non-pixel shader resource) |
| 5–8 | u0–u3 | 0x8 (unordered access) |

Buffers contain little-endian dwords. Compute-created buffers use the
existing resource handle map and are bounded to 262,144 bytes each.
Views may select subranges. The implementation rejects views of textures,
guest-backed resources in this host-owned compute subset, wrong-device,
destroyed or out-of-range resources, and resource aliasing between an
active UAV and another active view. Root signatures, pipelines and heaps
referenced by extant lists cannot be destroyed. A recording compute list
holds resources through its current table; a stale view after the list is
closed is rejected at execution. The root signature and descriptor format
are the synthetic compute layout and do not extend the RTS0 codec.

The context bounds live compute-created buffers, roots and pipelines to
64 of each and a compute list to 64 commands. Each group axis is 1–64,
the product is at most 256 groups, and at most 65,536 threads execute per
dispatch. Metal additionally checks the actual device and pipeline
threadgroup limit at runtime.

## Shader contract

`xenora_shader::compile_guest_compute` accepts original little-endian
gfx1030 instruction bytes and produces a verified MSL kernel and binding
requirements. The initial whole groups consist of complete Wave32 waves.
VGPRs v0, v1 and v2 contain the flattened global invocation, local
threadgroup invocation and flattened group index respectively, with x
varying fastest. These initial VGPRs are immutable. SGPR descriptor bases
0, 4, 8 and 12 select t0–t3, 16, 20, 24 and 28 select u0–u3, and base
32 selects b0. These are synthetic binding selectors, and no raw guest
hardware descriptors are interpreted.

The compiler verifies register initialization and wait domains. The subset
includes dword indexed MUBUF loads and stores, scalar CBV loads, integer
moves, addition/subtraction, logic and shifts, and one provably uniform
runtime countdown loop driven by b0 word zero (1–64 iterations). The loop
uses subtraction by one, an unsigned equality test against zero and a
backward SCC-zero branch. Divergent EXEC and other branch shapes are
refused. Dword UAV stores use the unique global v0 index, and a UAV slot
has a single access class in a program (read-only, lane-disjoint stores,
or non-returning integer atomic adds). Additions wrap modulo 2^32, so
contending non-returning atomic additions have deterministic final sums.

Each threadgroup owns 1,024 bytes of zero-initialized local data share
(LDS). A dword LDS address is in bytes and must be aligned and within
the group allocation. Ordinary stores must have a proved disjoint
local-lane address (local index shifted by two). `ds_read_b32`,
non-returning `ds_add_u32` and `s_barrier` work across all waves of the
same group. LDS accesses are separated by completed waits and group
barriers, including loop boundaries. The independent CPU execution steps
all group lanes in lockstep with one private LDS array per group. Its
independent decoder may recognize additional equivalent encodings. The
compiler's admission gate applies before either backend executes a guest
pipeline.

The Metal kernel uses eleven separate buffer bindings for b0, t0–t3,
u0–u3, logical lengths and dimensions, and a fault word. It dispatches
full three-dimensional threadgroups on a native Metal command encoder.
All dynamic indices are checked against their declared logical ranges
before access. A fault is reported after completion while every lane
still participates in required barriers. No UAV data is published on
fault. Each successful dispatch starts from the current UAV contents
and returns new owned word arrays, with no software fallback in native
mode. The original one-dimensional two-buffer compiler and host compute
APIs keep their existing contracts.

## Verification

Class A local evidence (`CLAIM-GUEST-COMPUTE-METAL`): both PE integration
tests and all three focused native Metal tests passed on one Apple M1 Max
with macOS 27.2.1 under Metal API and shader validation. The PE reports
matched the independent integer oracle bit for bit on the three execution
paths. Native host tests additionally compared the four group widths and
checked runtime faults against the original CPU reference. The normal
`xenora run --pe fixtures/pe/guest-compute-dispatch.exe --experimental`
entry also reached guest exit 0 in both graphics backend modes. The
compute witness returns data in guest memory and submits no presentation.
Maintainer acceptance is pending.

The original `fixtures/rdna2/guest-compute-dispatch.s` kernel uses all
nine CBV/SRV/UAV slots, a runtime loop, LDS reduction and two global UAV
atomic-add banks. The PE witness `fixtures/pe/guest-compute-dispatch.c`
uses eight 64-thread groups in a 2×2×2 grid, records two dispatches,
signals a fence, reads back all four UAVs and exercises refused
shader, descriptor, dispatch and dynamic range requests. Its report
contains 1,033 UAV dwords, compared word-for-word with independent
integer arithmetic. A separate LDS kernel exercises ordinary writes
and group barriers inside a uniform loop across multiple waves.

```sh
fixtures/pe/build-guest-compute-dispatch.sh --check
cargo test --locked -p xenora-shader -p xenora-ref
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-metal --features gpu-tests --test guest_compute_dispatch -- --test-threads=1
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-loader --features gpu-tests --test guest_compute_dispatch -- --test-threads=1
```

The verified subset is integer dword computation with the synthetic compiler
and resource layout. Arbitrary RDNA2 compute instructions, texture-based
compute, divergent group barriers, returning contending atomics, shader
containers and game/console execution are outside this contract.
