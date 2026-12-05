# Guest graphics command path

Xenora's guest runtime can execute x86-64 programs, load original PE32+
executables, and translate gfx1030 vertex and pixel stages to Metal. What it
could not do, until this interface, was let a *guest program* author graphics
work. The D3D12-style runtime in `crates/loader/src/graphics.rs` offered
devices, command queues, allocators, command lists, resources, descriptor
heaps, root signatures, shader resource views, samplers, index buffers and
draws, but only as a Rust API that the guest could not reach.

The earlier prototype, `xenora_fixture.dll!SubmitGuestDraw`, did not close
that gap. It created its own device, queue, allocator and command list, read
one hardcoded 48-byte vertex buffer from a guest address, issued one
three-vertex draw with a caller-supplied clear colour, and returned a pixel
*count*. The guest could not create its own resources, bind its own index
buffer or render target, read a framebuffer back, or keep a device across
calls. A feature that exists inside the Metal backend but cannot be reached
from guest execution is not guest compatibility.

This document specifies the interface that closes it.

Guest programs can also use the [bounded guest DXGI swapchain subset](dxgi-swapchain.md) to obtain a live render-target surface alias and explicitly present the current back-buffer.

## Module and calling convention

The guest graphics path is exported from `xenora_graphics.dll`. It is a
separate module from `xenora_fixture.dll` so that the prototype services and
their existing fixtures keep working unchanged.

Every export uses the Win64 calling convention and returns an `HRESULT`
(`i32`) in `RAX`. `S_OK` is `0`. Failure codes are the usual Win32 values
mapped into `HRESULT` form, so `E_INVALIDARG` is `0x80070057` and `E_FAIL` is
`0x80004005`.

Guest object handles are opaque `u64` values. They are generation-checked, so a
handle of a destroyed object never resolves to a new object that reuses its
slot. Zero is not a valid handle. The guest passes a handle back exactly as it
received it; a handle is never a host pointer.

Creation exports that return an object handle require a non-null pointer to
eight writable guest bytes. They return `E_INVALIDARG` for an invalid output
before creating the object.

| Export | Arguments (Win64 order) | Effect |
| --- | --- | --- |
| `XenoraCreateDevice` | `ppDevice` | Creates a device and writes its handle to `*ppDevice`. |
| `XenoraCreateCommandQueue` | `device`, `listType`, `ppQueue` | Creates a command queue. `listType` must be `0` (direct). |
| `XenoraCreateFence` | `device`, `initialValue`, `ppFence` | Creates a device-owned timeline fence at a `u64` value and writes its handle to `*ppFence`. |
| `XenoraQueueSignal` | `queue`, `fence`, `value` | Signals the fence after earlier work and waits on that queue. |
| `XenoraQueueWait` | `queue`, `fence`, `value` | Records a dependency for the next execute or signal on the queue. |
| `XenoraGetFenceCompletedValue` | `fence`, `pValue` | Writes the completed `u64` value to eight writable guest bytes at `pValue`. |
| `XenoraDestroyFence` | `fence` | Destroys a fence once all applicable queue waits have been consumed. |
| `XenoraCreateCommandAllocator` | `device`, `listType`, `ppAllocator` | Creates a command allocator. `listType` must be `0`. |
| `XenoraCreateCommandList` | `device`, `allocator`, `listType`, `ppList` | Creates a recording command list. `listType` must be `0`. |
| `XenoraCreateBuffer` | `device`, `guestAddr`, `byteLength`, `ppResource` | Creates a buffer whose contents are the `byteLength` guest bytes at `guestAddr`. |
| `XenoraCreateRenderTarget` | `device`, `width`, `height`, `ppResource` | Creates an `R8G8B8A8_UNORM` two-dimensional render target. |
| `XenoraCreateDepthStencil` | `device`, `width`, `height`, `ppResource` | Creates a `D32_FLOAT` depth resource with each dimension in `1..=512`. This legacy creation call has no stencil plane. |
| `XenoraCreateTexture2D` | `device`, `width`, `height`, `format`, `guestAddr`, `ppResource` | Creates a single-level 2D texture from tightly packed `R8G8B8A8_UNORM` texels (28) or `BC1_UNORM` blocks (71) at `guestAddr`. `guestAddr` may be `0` for a texture with no guest backing. |
| `XenoraCreateTexture2DFromDesc` | `device`, `guestDesc`, `ppResource` | Creates a 2D texture with one to eight mip levels from an 8-byte aligned, 64-byte guest block: the Win64 `D3D12_RESOURCE_DESC` (56 bytes) followed by Xenora's extension, the `u64` guest address of the tightly packed mip chain, level 0 first (`0` for none). See [Mip chains](#mip-chains). |
| `XenoraSetVertexBuffer` | `list`, `slot`, `resource`, `offset`, `stride` | Binds a vertex buffer at `slot`, which must be `0`. `stride` is the size of one vertex record in bytes and must be at least 16. |
| `XenoraSetIndexBuffer` | `list`, `resource`, `offset`, `dxgiFormat` | Binds an index buffer. `dxgiFormat` is `57` (`R16_UINT`) or `42` (`R32_UINT`). |
| `XenoraSetRenderTarget` | `list`, `resource`, `clearColor` | Binds the colour target and the clear colour. `resource` may be `0` for no target. `clearColor` is packed `R | G<<8 | B<<16 | A<<24`. |
| `XenoraSetViewport` | `list`, `width`, `height` | Sets the viewport. Both dimensions must be in `1..=4096`. |
| `XenoraDraw` | `list`, `vertexCount`, `instanceCount`, `startVertex` | Records a non-indexed draw. |
| `XenoraDrawIndexed` | `list`, `indexCount`, `instanceCount`, `startIndexBase` | Records an indexed draw. `startIndexBase` packs `startIndex` in the low 32 bits and a sign-extended 16-bit `baseVertex` in the high 32 bits. |
| `XenoraCloseCommandList` | `list` | Ends recording so the list can be executed. |
| `XenoraExecuteCommandLists` | `queue`, `list` | Executes a closed list. The rendered pixels are written into the bound render target. |
| `XenoraReadbackResource` | `resource`, `guestAddr`, `byteLength` | Copies exactly `byteLength` bytes from the start of a resource into guest memory at `guestAddr`. A zero length, a length beyond the resource, or an unwritable output span returns `E_INVALIDARG` without writing bytes. |
| `XenoraGetLastFrameInfo` | `ppInfo` | Writes four `u32`s: backend, width, height, draw count. |
| `XenoraCreateDescriptorHeap` | `device`, `heapType`, `numDescriptors`, `ppHeap` | Creates a descriptor heap. `heapType` is `0` (`CBV_SRV_UAV`) or `1` (`SAMPLER`). |
| `XenoraCreateShaderResourceView` | `device`, `heap`, `slot`, `resource`, `format` | Writes a shader resource view over `resource` into the heap slot. The format must equal the resource's. |
| `XenoraCreateShaderResourceViewFromDesc` | `device`, `heap`, `slot`, `resource`, `guestViewDesc` | Writes a `Texture2D` view with an explicit mip range from an 8-byte aligned, 40-byte guest `D3D12_SHADER_RESOURCE_VIEW_DESC`. |
| `XenoraCreateSampler` | `device`, `heap`, `slot`, `filter`, `addressU`, `addressV`, `addressW` | Writes a sampler into the heap slot. The filter must be `0` (point). U and V each accept clamp (`1` or `3`), mirror (`2`), or mirror-once (`5`); W must be clamp. |
| `XenoraCreateSamplerFromDesc` | `device`, `heap`, `slot`, `guestDesc` | Reads one aligned 52-byte `D3D12_SAMPLER_DESC` from guest memory. Unlike the legacy call, U/V value `1` means wrap; border (`4`) uses the supplied colour. |
| `XenoraCreateRootSignature` | `device`, `srvParameter`, `samplerParameter`, `ppRootSignature` | Creates a root signature with exactly two pixel-stage descriptor tables: one for the shader resource view at root parameter index `srvParameter` and one for the sampler at `samplerParameter`. The two indices must differ. |
| `XenoraCreateRootSignatureRts0` | `device`, `payloadAddress`, `payloadBytes`, `ppRootSignature` | Creates a root signature by decoding a standalone RTS0 payload from guest memory. The payload address must be 4-byte aligned and the length must be a nonzero whole-DWORD length of at most 64 KiB. The runtime requires an unambiguous pixel-visible SRV binding for `t0` and sampler binding for `s0` in register space 0. Descriptor tables may use bounded multi-descriptor SRV or sampler ranges, explicit offsets or `APPEND`, and unused tables for other stages; every range must fit the 64-descriptor heap bound. Root constants, root descriptors other than one direct vertex-or-all-visible b0 CBV, CBV/UAV ranges, static samplers, nonzero root flags and descriptor-range flags are rejected rather than ignored. |
| `XenoraSetDescriptorHeaps` | `list`, `srvHeap`, `samplerHeap` | Binds at most one heap of each type. A heap of `0` means no heap of that type. |
| `XenoraSetGraphicsRootSignature` | `list`, `rootSignature` | Binds the root signature. |
| `XenoraSetGraphicsRootDescriptorTable` | `list`, `rootParameterIndex`, `heap`, `slot` | Binds the descriptor table for one root parameter. |
| `XenoraCreateGraphicsPipelineState` | `device`, `rootSignature`, `vsAddress`, `vsBytes`, `psAddress`, `psBytes`, `ppPipeline` | Compiles the bounded gfx1030 vertex/pixel pair with `xenora-shader` at creation time and writes a pipeline handle. Each shader image is a nonzero whole-DWORD guest span of 4 through 1,024 bytes. Shader verification or compilation failure returns `E_INVALIDARG`; nothing is deferred silently to draw time. |
| `XenoraSetPipelineState` | `list`, `pipeline` | Binds a translated graphics pipeline. |
| `XenoraSetGraphicsRootConstantBufferView` | `list`, `rootParameterIndex`, `address` | Binds a direct root `b0` constant buffer view. The address must be nonzero and 256-byte aligned. Execution reads only the byte extent proven by shader compilation, rounded to a 256-byte binding and bounded by 4 KiB. |
| `XenoraSetDepthStencilTarget` | `list`, `resource` | Binds a `D32_FLOAT` depth target; `0` unbinds it. |
| `XenoraClearDepthStencilView` | `list`, `resource`, `depthBits` | Clears depth to the `f32` bit pattern in `depthBits`; the value must be in `0..=1`. Stencil clearing is unsupported. |
| `XenoraSetDepthStencilState` | `list`, `test`, `write` | Selects depth testing (`Less` when enabled, otherwise `Always`) and depth writes for translated draws. |
| `XenoraCreateTranslatedDepthStencil` | `device`, `width`, `height`, `ppResource` | Creates a combined D32_FLOAT/S8 resource with dimensions in `1..=512`. |
| `XenoraCreateTranslatedPipelineState` | `device`, `rootSignature`, `vsAddress`, `vsBytes`, `psAddress`, `psBytes`, `configAddress`, `ppPipeline` | Compiles the shader pair as above with the [translated pipeline configuration](#translated-attachment-abi). |
| `XenoraSetTranslatedRenderTargets` | `list`, `bindingsAddress`, `count` | Binds one to four contiguous color targets with per-target load or clear actions. |
| `XenoraSetTranslatedDepthStencil` | `list`, `resource`, `clearFlags`, `depthBits`, `stencil` | Binds depth and stencil with independent clear flags: bit 0 clears depth and bit 1 clears stencil. Zero flags load the existing contents; zero resource unbinds the target. |
| `XenoraSetTranslatedStencilReference` | `list`, `reference` | Sets the shared front/back stencil reference in `0..=255`. |
| `XenoraSetTranslatedConstantBuffer` | `list`, `stage`, `slot`, `address`, `byteLength` | Binds a constant buffer at `b0`–`b3` for vertex stage (0) or pixel stage (1). |
| `XenoraSetScissorRect` | `list`, `left`, `top`, `right`, `bottom` | Sets the half-open scissor rectangle in integer pixel coordinates. |
| `XenoraDestroyResource` | `resource` | Destroys a resource. |
| `XenoraDestroyCommandList` | `list` | Destroys a command list. |
| `XenoraDestroyCommandAllocator` | `allocator` | Destroys a command allocator. |
| `XenoraDestroyCommandQueue` | `queue` | Destroys a command queue. |
| `XenoraDestroyDevice` | `device` | Destroys a device. |

`XenoraGetLastFrameInfo` reports the backend that produced the last frame:
`0` for the deterministic software reference rasteriser and `1` for native
Metal. A guest that reports the wrong backend has not run on the GPU, and the
integration test checks this value rather than assuming it.

## Timeline fences

The queue and fence must belong to the same device. `XenoraQueueWait` records
the dependency and returns immediately. The next execute or signal applies it.
If its producer has yet to submit a sufficient signal, that operation returns
`HRESULT_FROM_WIN32(ERROR_TIMEOUT)` (`0x800705B4`). The queue retains the wait so
the guest can submit the producer signal and retry. Signals can repeat their
current value or increase it. Decreasing signals and `UINT64_MAX` are invalid.
The runtime allows 16 live fences and eight distinct pending fences per queue.

A native graphics context uses its configured Metal shared-event factory. The
software reference applies the same ordering with an in-memory timeline.
A device with a live fence, or a fence with a pending queue wait, cannot be
destroyed. Those refusals return `E_ACCESSDENIED`.

## Resource lifetime

Destruction is ordered, and the order is enforced rather than assumed.

- A device cannot be destroyed while a queue, allocator, command list or
  resource created from it is still alive.
- A command allocator cannot be destroyed while a command list created from it
  is still alive.
- A command list cannot be destroyed while it is still recording. Close it
  first.
- A resource cannot be destroyed while a recording command list references it.
- A command queue cannot be destroyed while a command list it submitted is
  still alive.

Each refusal is an explicit error, not a silent success and not a use-after-free.

## Vertex layout

A vertex record is `stride` bytes. A flat draw is a triangle list: it starts at
the start vertex, reads a `float4` position per vertex at the bound stride and
draws every complete triangle, so a flat guest may bind 16-byte records. A
textured draw reads a `float4` texture coordinate after each position and
therefore needs a stride of at least 32 bytes.

## Textured draws

A guest that wants a sampled texture binds it in the usual order:

1. Create the texture with `XenoraCreateTexture2D` (one level) or
   `XenoraCreateTexture2DFromDesc` (a [mip chain](#mip-chains)), pointing at
   guest memory that holds its pixels.
2. Create a `CBV_SRV_UAV` descriptor heap and a `SAMPLER` descriptor heap.
3. Create a shader resource view over the texture in a slot of the first heap,
   and a sampler in a slot of the second.
4. Create a root signature whose descriptor tables can resolve the view at
   `t0` and the sampler at `s0`; the legacy positional helper creates exactly
   those two tables, while RTS0 may add bounded ranges and unused tables.
5. Record `XenoraSetDescriptorHeaps`, `XenoraSetGraphicsRootSignature` and one
   `XenoraSetGraphicsRootDescriptorTable` per root parameter, then the
   viewport, the render target, the vertex buffer and the draw.

The service computes the CPU and GPU descriptor handles for a heap slot
internally, so a guest never performs descriptor handle arithmetic and never
sees a host pointer. A slot beyond the heap's descriptor count is refused.

## Mip chains

`XenoraCreateTexture2DFromDesc` reads the public Win64 resource description.
Xenora accepts dimension `TEXTURE2D`, alignment `0` or 65536, one array slice,
one sample, unknown layout, no flags, format `R8G8B8A8_UNORM` (28) or
`BC1_UNORM` (71), at most 512 by 512 texels, and `MipLevels` from 1 to the full
chain of the size (never more than 8). `MipLevels` 0, which asks Direct3D 12 for
the full chain, is refused. Every level of a BC1 texture must have dimensions
that are multiples of four, so an 8 by 8 BC1 texture may have two levels but not
three. Levels are packed one after another without padding; this is Xenora's
guest layout, not a Direct3D 12 subresource footprint.

`XenoraCreateShaderResourceViewFromDesc` accepts the view dimension
`TEXTURE2D`, the default four-component mapping (`0x1688`), plane slice 0, a
`ResourceMinLODClamp` of 0, the resource's own format, and a range that starts at
`MostDetailedMip` inside the resource and covers a positive number of levels, or
`0xFFFFFFFF` for the rest. A textured draw samples the view's most detailed mip.
The draw path samples at level zero only, so the other levels of a view are
never selected by level of detail.


## Translated pipelines, constant buffers and depth

The legacy translated pipeline ABI executes complete indexed triangle-list draws
using RDNA2 shaders translated by `xenora-shader`, rather than the fixed
three-position shader used by the legacy guest path. The root signature still
needs the pixel-visible `t0` SRV and `s0` sampler tables; it may additionally
contain one direct root CBV descriptor for `b0`, whose visibility is vertex or
all. The pipeline creation call compiles and verifies both shader binaries
immediately. The legacy root-binding path provides one shared vertex/pixel `b0` binding;
additional stage-slot bindings are described below. A missing required CBV,
a misaligned CBV address, an unsupported texture or sampler, or a mismatched
depth target causes an explicit error.

Positions are a `float4` at the start of each vertex record and translated
vertex attributes (texture coordinates in the validated fixture) are the next
`float4`, so the stride must be at least 32 bytes. The draw executes as one
indexed scene in API order, preserving depth ordering across triangles. The
validated scene uses the RDNA2 `x9-mvp-vs` and `x9-sample-ps` fixtures, a
256-byte matrix constant buffer whose first 64 bytes are read through scalar
constant-cache loads, a 2×2 RGBA8 texture, a 512×512 RGBA8 target and a
512×512 `D32_FLOAT` depth attachment. The software-reference integration test
checks every one of the 262,144 color texels and 262,144 depth words against
independently derived analytic values. The reference and extended Metal
backends preserve attachment contents across successive translated indexed draws in a command list. The original
Rust Metal callback accepts only one cleared draw and explicitly rejects
requests beyond that contract. Stencil requires the extended pipeline ABI.

## Translated attachment ABI

The extended guest pipeline is a synthetic Xenora ABI using a bounded shader
contract and public D3D12 enumeration values. It accepts one to four contiguous
RGBA8 pixel color exports, optional depth export, per-target blend state and
channel write masks, D32_FLOAT depth comparison and writes, S8 stencil state,
scissor, and independent vertex and pixel stage constant buffers. Existing
single-target entry points remain available.

The `XenoraCreateTranslatedPipelineState` configuration is 192 bytes, aligned
to four bytes, containing 48 little-endian unsigned 32-bit words. Shader spans
are 4–1024 bytes in whole DWORDs, as in the legacy creation call. The number of
color targets must match the compiled shader's color export count.

| Word index | Field |
| --- | --- |
| 0 | Color target count (1–4) |
| 1 | Depth comparison |
| 2 | Depth write enable |
| 3 | Stencil enable |
| 4–5 | Stencil read mask, write mask (each 0–255) |
| 6 | Front counter-clockwise winding (boolean) |
| 7 | Reserved, zero |
| 8–39 | Four consecutive eight-word color records, one for each target |
| 40–43 | Front stencil face |
| 44–47 | Back stencil face |

A color record contains the write mask (R=1, G=2, B=4, A=8; any combination
0–15), blend enable, source RGB factor, destination RGB factor, RGB operation,
source alpha factor, destination alpha factor and alpha operation, in that
order. Unused color records must contain all zeroes. Disabled blend records
must have zeroes in all six factor and operation fields. A stencil face record
contains comparison, stencil-failure operation, depth-failure operation and
pass operation. Disabled stencil requires zero masks and zero face records.
Boolean words must be either 0 or 1.

| Enumeration | Accepted values |
| --- | --- |
| Comparison | 1 Never, 2 Less, 3 Equal, 4 LessEqual, 5 Greater, 6 NotEqual, 7 GreaterEqual, 8 Always |
| Blend factor | 1 Zero, 2 One, 3 SourceColor, 4 OneMinusSourceColor, 5 SourceAlpha, 6 OneMinusSourceAlpha, 7 DestinationAlpha, 8 OneMinusDestinationAlpha, 9 DestinationColor, 10 OneMinusDestinationColor |
| Blend operation | 1 Add, 2 Subtract, 3 ReverseSubtract, 4 Min, 5 Max |
| Stencil operation | 1 Keep, 2 Zero, 3 Replace, 4 IncrementClamp, 5 DecrementClamp, 6 Invert, 7 IncrementWrap, 8 DecrementWrap |

Alpha blend factors exclude 3, 4, 9 and 10. Other enumeration values
are rejected. The descriptor uses Xenora's own 192-byte wire layout. Its values and alpha
factor restrictions follow the public D3D12
[blend factors](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_blend),
[blend operations](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_blend_op),
[render-target blend descriptor](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ns-d3d12-d3d12_render_target_blend_desc),
[comparison functions](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_comparison_func)
and [stencil operations](https://learn.microsoft.com/en-us/windows/win32/api/d3d12/ne-d3d12-d3d12_stencil_op).

`XenoraSetTranslatedRenderTargets` reads `count` records from an eight-byte
aligned address. Each record is 16 bytes, containing a resource handle (u64),
action (u32), and packed RGBA clear value (u32, with R in the low byte).
Action 0 loads the existing contents and requires a zero clear value.
Action 1 clears the target to the supplied color. Target handles must be
distinct and belong to the same device. All bound color targets and the
optional depth/stencil target must match the viewport dimensions.
Color targets must be in RENDER_TARGET state and depth targets in DEPTH_WRITE
state. The vertex buffer permits COMMON or a read-only state containing
VERTEX_AND_CONSTANT_BUFFER. The index buffer additionally permits INDEX_BUFFER
or the VERTEX_AND_CONSTANT_BUFFER state assigned by legacy guest buffer
creation. A sampled texture permits COMMON or a read-only state containing
PIXEL_SHADER_RESOURCE. Compatible combined read-only flags are accepted;
exclusive write states are rejected for draw inputs. The command queue and
resources must belong to the command list's device.

For `XenoraSetTranslatedDepthStencil`, the depth clear value is the bit
pattern of a finite float in [0,1] and the stencil clear is an unsigned byte.
Clear values for planes that are not cleared must be zero, and an unbind
requires zero flags and values. A depth-only resource can still be bound,
provided no stencil clear or enabled stencil test is requested. Enabled
depth writes, a depth comparison other than Always, stencil testing or shader
depth export require a depth attachment.

Readback of the RGBA8 targets uses tightly packed, row-major RGBA bytes as
before. For a combined D32_FLOAT/S8 resource with N = width × height pixels,
`XenoraReadbackResource` exposes 5N bytes: N little-endian IEEE 754 binary32
depth words followed by N stencil bytes in the same row-major order. There
is no interleaving or row padding. The legacy D32_FLOAT resource still exposes
4N depth bytes.

Constant buffer bindings use nonzero addresses aligned to 256 bytes and
lengths in 256-byte increments from 256 through 4096. For each shader-used
slot, execution checks the guest-declared span and the shader-required extent
rounded up to 256 bytes, then passes the required padded bytes to the backend.
Bindings are independent between stages; unused slots need no binding.
Changing the root signature invalidates stage-slot bindings. Changing the
pipeline alone retains them.
The extended stage-slot bindings are independent of the legacy root-CBV
descriptor layout. An extended pipeline may use the legacy root CBV for
vertex `b0` if no explicit vertex-slot binding exists. Pixel `b0` requires
its own stage-slot binding. The legacy pipeline retains its shared vertex
and pixel root-CBV behavior. Pixel texture sampling retains the existing pixel
`t0`/`s0` binding contract, with a level-zero RGBA8 view and point-clamp sampler.

The extended translated path records indexed triangle-list draws in API
order. Each successful draw consumes the current load/clear actions, and subsequent
draws retain the previous attachment contents unless a new binding requests
a clear. Pipeline state, attachments, stage constant bindings and scissor
can change between draws. Scissor bounds must lie inside the viewport;
negative or inverted rectangles are rejected. An empty scissor applies loads
and clears without covered pixels. Geometry remains in the bounded 32-byte
minimum vertex layout; the software reference requires clip W equal to one
and refuses covered pixel centers exactly on triangle edges. Each successful draw commits its own attachment readbacks.
After the entire command list succeeds, the last-frame record describes the
first color target of its last draw and the number of draws. A later draw
error leaves previously committed attachments intact and does not publish an
incomplete frame record. The host reference and native Metal
attachment operations are described in
[Graphics draw and blend contracts](../interfaces.md#graphics-draw-and-blend-contracts).
The original two-pass PE witness has passed under both the ARM64 DBT and
x86-64 interpreter on the software reference and native Metal on Apple M1
Max. Each execution matches exact known answers for four 4×3 RGBA8 targets
(192 bytes), twelve depth words (48 bytes), twelve stencil bytes and the frame
metadata, including its backend identifier (class A,
`CLAIM-GUEST-TRANSLATED-ATTACHMENTS`). Native host-level fixture evidence is
recorded separately. The combined guest suite passed all ten tests with
Metal API and shader validation enabled, including the legacy path, rejected
write-state geometry and cross-device queue checks. Independent project
acceptance and Xbox execution remain unverified.

Host Metal attachment tests run under API and shader validation also reported
zero process heap leaks at exit in the selected native workloads. The complete
PE test process reports allocations from GameInput v0 service-name registration
in both reference and native runs: 74 allocations (3,136 bytes) per registry
registration, with no reported leak stack attributed to the translated graphics
or Metal path in these runs. These heap observations do not establish the
lifetime of every GPU allocation or other guest service.

## The execution path

A guest draw now travels the whole way:

```
guest PE32+ executable
  -> loader maps, relocates, binds imports
  -> guest calls xenora_graphics.dll exports
  -> services drive the GraphicsContext
  -> graphics commands are recorded and validated
  -> the backend renders (software reference, or native Metal)
  -> Metal runs the translated gfx1030 vertex and pixel stages
  -> pixels are written into the bound render target resource
  -> XenoraReadbackResource copies them into guest memory
  -> the guest inspects them and exits with a status
```

The native path crosses backend closure boundaries, so
`crates/loader` stays free of a direct Metal dependency and the software
reference rasteriser remains the default on hosts without a GPU.

## Limits

- No primitive restart. A flat draw is a triangle list with a discarded
  trailing partial triangle. Any positive instance count draws the image of
  one instance, and zero instances draw nothing. The guest service uses start
  instance zero. Textured non-indexed and indexed draws accept one
  instance of a triangle list, discarding a trailing partial triangle.
- Vertex records are a `float4` position, plus a `float4` texture coordinate
  for a textured draw.
- Render targets remain `R8G8B8A8_UNORM`. Sampled textures can also use `BC1_UNORM`, with both dimensions divisible by four. Both targets and textures are limited to 512 by 512 texels.
- The 2D point sampler supports clamp, mirror and mirror-once. Value `1` retains its legacy guest meaning of clamp, not wrap. The descriptor entry point additionally supports wrap and border on U/V; W remains clamp. It requires point filtering, zero bias and minimum LOD, finite nonnegative maximum LOD, anisotropy 1 and comparison NEVER. Border colours are transparent black, opaque black and opaque white.
- Descriptor heaps, shader resource views, samplers and root signatures are
  reachable. Root signatures can be built either through the legacy positional
  helper or a validated standalone RTS0 payload. The executable contract still
  samples only pixel-stage `t0` and `s0`, but RTS0 tables may contain bounded
  multi-descriptor SRV/sampler ranges, offsets and unused tables. One direct
  root CBV descriptor for vertex-or-all-visible `b0` is reachable by the
  translated pipeline path. Root constants, other root descriptors, CBV/UAV
  ranges, upload or readback heaps and render target views are outside this
  ABI. The extended translated path separately exposes stage-slot constant
  buffers and a combined D32_FLOAT/S8 attachment.
- Draw execution and readback are synchronous. Fences order work across guest
  queues.
- The `x86_64` guest architecture is decoded by Xenora; the guest is not an
  Xbox title and no console behaviour is established here.

## Reproducing

The original guest program is
[`tests/compat_fixtures/guest_graphics.c`](../../tests/compat_fixtures/guest_graphics.c).
Its build script is
[`tests/compat_fixtures/build-guest-graphics.sh`](../../tests/compat_fixtures/build-guest-graphics.sh),
which cross-compiles it to x86-64 PE32+ and checks that the tools it uses are
native ARM64. The integration test is
[`crates/loader/tests/guest_graphics_path.rs`](../../crates/loader/tests/guest_graphics_path.rs):

```sh
cargo test --locked -p xenora-loader --test guest_graphics_path -- --nocapture
```

The textured counterpart is
[`tests/compat_fixtures/guest_textured.c`](../../tests/compat_fixtures/guest_textured.c),
built by
[`tests/compat_fixtures/build-guest-textured.sh`](../../tests/compat_fixtures/build-guest-textured.sh)
and exercised by
[`crates/loader/tests/guest_textured_path.rs`](../../crates/loader/tests/guest_textured_path.rs):

```sh
cargo test --locked -p xenora-loader --test guest_textured_path -- --nocapture
```

`scripts/test-gpu.sh` runs the native Metal variants of the geometry and texture tests.

The two-queue fence workload is
[`fixtures/pe/guest-fence.c`](../../fixtures/pe/guest-fence.c). Rebuild or compare
the checked-in PE with `fixtures/pe/build-guest-fence.sh --check`. Run the software
reference test with `cargo test --locked -p xenora-loader --test guest_graphics_fences`.
Add `--features gpu-tests` for the native shared-event test on Apple Silicon.

The extended translated attachment witness is
[`fixtures/pe/guest-translated-mrt.c`](../../fixtures/pe/guest-translated-mrt.c).
Its two indexed draws change pipeline state, attachments, scissor and constant
buffers, then read back four color targets and both depth/stencil planes.
It also exercises invalid descriptor and binding calls and rejected draws
whose failures must preserve the successful frame and its attachments.
Rebuild or compare the freestanding PE with
`fixtures/pe/build-guest-translated-mrt.sh --check`. The CPU-engine reference
tests and opt-in native Metal tests are provided by:

```sh
cargo test --locked -p xenora-loader --test translated_guest_mrt
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-loader --features gpu-tests --test translated_guest_mrt -- --test-threads=1
```
