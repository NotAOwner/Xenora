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
produces for both `-msvc` and `-gnu` variants. This implementation follows
that convention; the empirical caller-side verification through a compiled
PE32+ witness remains open work below.

## Verification so far

- Four host-side integration tests drive the real service dispatch
  (`invoke`) end to end: object creation on all heap types, map/write/unmap
  round trips, copy execution through the queue with fence completion,
  allocator lifecycle enforcement, `Map` rejection on `DEFAULT` heaps and
  barrier-violation failure of an invalid copy. All pass; the suite also
  re-derives the argument-index bugs the tests caught during development.
- The compute execution core is the same `execute_compute_bound` interpreter
  path the D3D11 witness validates on both CPU engines.

## Honest gaps (not implemented in this slice)

- No PE32+ guest witness yet: the end-to-end proof is host-side through the
  same dispatch the trampolines use, not through a compiled guest binary on
  the interpreter/DBT.
- No graphics pipeline state objects, drawing, render/depth targets,
  viewports or swapchain integration (`IDXGISwapChain3` for D3D12 queues).
- No Metal execution path: dispatches run on the CPU reference interpreter
  only.
- Textures are admitted as allocations but copy-footprint subresource
  layouts are only partially honoured; sampler heaps and static samplers
  are accepted but not yet bound.
- `ID3D12Device` entries are registered directly (like the established
  dbghelp/d3d11 internal pattern) and not yet through typed `services.txt`
  rows.

These gaps are tracked in issue #2963 and define the follow-up slices.
