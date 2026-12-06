# Desktop `d3d12.dll` runtime: device, command lists, fences (in progress)

Xenora implements a first slice of the public desktop Direct3D 12 API on top
of the Xenora DXBC reference interpreter. This document states precisely
what is implemented, how the Win64 COM ABI is handled, and what remains open.

## Implemented surface (Class D: implemented, synthetically exercised)

- `d3d12.dll!D3D12CreateDevice` (feature levels 11_0 through 12_1, exact
  IID validation) and `D3D12GetDebugInterface` (`ID3D12Debug` with
  `EnableDebugLayer`).
- `ID3D12Device`: command queue/allocator/list/fence creation, committed
  resources on `DEFAULT`/`UPLOAD`/`READBACK` heaps, descriptor heaps,
  root signatures decoded from real `RTS0` blobs through the existing
  root signature codec, compute pipeline state creation with eager DXBC
  validation, `GetCopyableFootprints` with the documented 256-byte row
  pitch and 512-byte placement alignment, constant/shader/unordered
  access view creation into `CBV_SRV_UAV` heaps.
- `ID3D12Resource`: `Map`/`Unmap` restricted to upload and readback heaps
  (`DEFAULT` fails with `E_INVALIDARG` as documented), synthetic 256-aligned
  GPU virtual addresses, `GetDesc`/`GetGPUVirtualAddress`.
- `ID3D12GraphicsCommandList`: recording of pipeline/root/constant/table/
  direct bindings, `ResourceBarrier` transitions, buffer copies and
  `Dispatch`; `Close`/`Reset` lifecycle.
- `ID3D12CommandQueue::ExecuteCommandLists` validates that lists are closed,
  validates barrier before-states and copy/dispatch resource states, runs
  compute dispatches through `xenora_dxbc::interp::execute_compute_bound`
  with constant/SRV/UAV apertures bound per the root signature, applies
  copies, and retires allocators. `Signal`/`Wait` ordering is enforced.
- `ID3D12Fence`: CPU and queue signals with `SetEventOnCompletion` wired to
  real guest event objects so `WaitForSingleObject` wakes waiters.

## Win64 `sret` ABI conventions

Methods returning structures larger than 8 bytes by value (`GetDesc` on
resources, `GetResourceAllocationInfo`, `GetCopyableFootprints` layouts)
receive a hidden return pointer in `RDX`, shifting subsequent arguments.
`D3D12_CPU_DESCRIPTOR_HANDLE` and `D3D12_GPU_DESCRIPTOR_HANDLE` are 8-byte
trivially-copyable structs and are returned in `RAX` with no hidden pointer,
matching the clang `x86_64-pc-windows` behaviour the witness toolchain
produces. This is verified empirically: the witness is compiled by clang
with `--target=x86_64-pc-windows-msvc`, treats both descriptor-handle
getters as ordinary scalar-returning calls, and the returned heap-start
values round-trip correctly through view creation, table binding and the
verified dispatch output — a hidden-pointer (`sret`) convention would
misread the handle and fail those checks. The larger-than-8-byte
`D3D12_RESOURCE_DESC` getter follows the hidden-`RDX`-pointer convention,
which the witness does not yet exercise.

## Verification so far

- `fixtures/pe/d3d12-runtime/witness.exe` is an original freestanding PE32+
  guest (Clang/LLD, reproducible `--check`). It drives the real public
  surface: debug layer, device, command objects, an RTS0 root signature,
  a compute pipeline state (with damaged-bytecode rejection), committed
  resources on all three heap types, upload through `Map`, the exact
  barrier sequence, a one-group DXBC compute dispatch with root constants
  and direct root SRV/UAV descriptors, copy-back into a readback heap,
  queue signal plus `SetEventOnCompletion` waited through a real guest
  event, and exact verification of all four output words. Negative probes
  cover `Map` on `DEFAULT`, executing an open list and resetting a busy
  allocator. The witness passes on the x86-64 interpreter and the ARM64
  DBT at quanta 1 and 64 (two harness tests, green).
- The witness caught real defects during development: three argument
  indexing bugs, the transition-barrier struct offsets and the
  root-descriptor aperture mapping, each fixed at the root.
- Four host-side integration tests drive the same dispatch end to end
  for the copy pipeline, allocator lifecycle and barrier-violation
  diagnostics.

## Honest gaps (not implemented in this slice)

- No graphics pipeline state objects, drawing, render/depth targets,
  viewports or swapchain integration (`IDXGISwapChain3` for D3D12 queues).
- No Metal execution path: dispatches run on the CPU reference interpreter
  only.
- Textures are admitted as allocations but copy-footprint subresource
  layouts are only partially honoured; sampler heaps and static samplers
  are accepted but not yet bound.
These gaps are tracked in issue #2963 and define the follow-up slices.
