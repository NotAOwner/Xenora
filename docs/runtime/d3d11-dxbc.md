# Guest Direct3D 11 and DXBC execution

Xenora exposes original, bounded desktop Direct3D 11 (D3D11) guest services
for authored PE32+ x86-64 programs. The device and immediate context consume
Shader Model 5.0 DirectX Bytecode (DXBC). The reference interpreter executes
the admitted shader and graphics state on the CPU. Hosted native execution
generates Metal Shading Language (MSL), runs the same resource snapshots on
Apple Silicon Metal and compares their readback with the reference before
committing the result.

## Device and object model

`d3d11.dll!D3D11CreateDevice` supports the synthetic hardware driver with no
explicit adapter and SDK version 7. The default feature level is the bounded
11.0 profile. An explicit list selects 11.0 when present, in caller preference
order. Unknown SDK versions, invalid driver/adapter combinations, unsupported
creation flags and malformed output pointers return HRESULTs. Feature-only
probes are supported. Feature level 11.0 identifies the admitted synthetic
shader profile and carries no full Windows hardware capability certification.
`CheckFeatureSupport` exposes threading and D3D11 options without advertising
optional capabilities.

The variant `D3D11CreateDeviceAndSwapChain` creates a synthetic USER32
windowed, two- or three-buffer DXGI flip swapchain. It supports RGBA8 and BGRA8
formats at dimensions from 1 to 512 pixels, one sample per pixel, and a
render-target output. Fullscreen, legacy discard effects, multisampling and
additional flags are outside this interface. The device exposes a separate
IDXGIDevice interface pointer with a single controlling IUnknown. Its adapter
and factory identities are shared with the swapchain.

The Win64 virtual method table (vtable) follows the public interface
inheritance and ordering. ID3D11Device has 43 slots, ID3D11DeviceContext has
115, and each resource/view/state object includes its inherited interfaces.
The device, children, views and immediate-context bindings retain references
to their owners or resources. Released guest identities are reserved to
prevent accidental reuse. The immediate context can be reacquired at the same identity with its
bindings and private data while a direct device reference remains. If the
device is retained exclusively through other children or a swapchain, the
runtime retires dormant context state to break reference cycles. Private byte data is bounded to 4 KiB per object. Interface-valued
private data is unsupported.

Unsupported HRESULT methods return explicit failures. A void or scalar
method has no HRESULT return channel, so invalid or unsupported calls stop the
guest with a corresponding process-exit status. Deferred contexts,
geometry/hull/domain shaders, class linkage, advanced queries, shared
resources and additional interface versions are outside the admitted profile.

## Resources and context

The runtime supports these resource and binding operations:

| Guest operation | Admitted contract |
| --- | --- |
| CreateBuffer | Default, immutable, dynamic and staging buffers. Vertex, index, constant and structured/raw shader-resource and unordered-access views. Constant buffers are aligned to 16 bytes and at most 64 KiB. |
| CreateTexture2D | One mip, array element and sample, tightly packed RGBA8, BGRA8, R32 float/integer and D32/D24S8 depth formats. Initial texture data accepts a checked row pitch. |
| CreateInputLayout | Checked DXBC signature, case-insensitive ASCII semantic name and exact index, type/mask and aligned offset validation. The execution profile gathers two float4 registers from per-vertex buffers. |
| CreateVertexShader, CreatePixelShader, CreateComputeShader | Checked container extent, chunk overlap, retail DXBC digest, signatures and stage; the supported execution subset is validated before native submission. |
| CreateRenderTargetView, CreateDepthStencilView, CreateShaderResourceView, CreateUnorderedAccessView | Resource identity, owner, format and bind flags, with bounded buffer ranges or a single texture subresource. |
| Map/Unmap | Staging read/write/read-write and dynamic write-discard, with bounded guest allocations and explicit double-map refusal. Dynamic vertex/index write-no-overwrite is synchronous. |
| UpdateSubresource, CopyResource, CopySubresourceRegion | Checked subresource, box, pitch, format and size; mapped or immutable destination restrictions. |
| IA/VS/PS/CS/RS/OM setters | Immediate context retains bound objects, validates their types and device ownership, and clears conflicting input bindings when an overlapping output is selected. |
| ClearRenderTargetView, ClearDepthStencilView | Exact packed color and depth/stencil writes to live resources. |
| Draw, DrawIndexed, Dispatch, Flush | Synchronous bounded execution with immediate resource updates. Indexed draws use 16- or 32-bit indices. Flush has no deferred work. |

Each resource is at most 64 MiB, with a total of 128 MiB of resource storage
per process; texture dimensions are at most 4096 for storage. The object
identity table admits at most 4096 identities over the process lifetime,
including retired identities. The context records resource
binding conflicts in a process-local diagnostic counter. Unsupported
formats, subresources, shader operators or pipeline states are refused
explicitly.

## Shader execution

Compute admits one-dimensional complete threadgroups and distinct b0 constant
buffer, t0 stride-four structured SRV and u0 lane-owned raw or stride-four
structured UAV apertures. The interpreted shader checks memory, instruction
and loop budgets and group synchronization. Native MSL uses three separate
Metal buffers and the declared threadgroup size, and all returned UAV words
are compared with CPU output. Each aperture and dispatch has at most 65,536
words or lanes. Shader resource slots beyond the admitted slots and
cross-lane UAV writes are unsupported.

Raster accepts bounded triangle lists of up to 1023 gathered vertices and at
most a 512-by-512 color target. Vertex constants are separate from the two
vertex input registers. The admitted synthetic VS/PS pair links vertex output
o1 to pixel input v0, checking semantic, index, type and mask. The output
merger supports a single RGBA8/BGRA8 color attachment, one positive-extent viewport and
scissor, solid fill, culling and depth comparison/write. Depth values are
D32 float or D24 normalized with preserved eight-bit stencil. Stencil
testing/update, depth bias, wireframe, depth-clamp mode, multisampling and
multiple render targets are unsupported. The native D24 path converts packed
depth to a Metal depth32/stencil8 attachment and converts the readback to
packed depth and stencil; CPU comparison is required and precision-sensitive
cases may be refused.

Pixel sampling supports one RGBA8/BGRA8 texture and one point or linear
sampler with clamp or wrap addressing. The blend profile supports
source-alpha/inverse-source-alpha RGB blending, the admitted alpha equations
and a per-channel write mask. The CPU and Metal paths both start from the
existing color and depth contents and preserve pixels outside coverage,
scissor and successful depth tests. The CPU preflight checks the concrete
shader inputs; native rendering validates the result byte for byte, including
the packed depth words. Native library, pipeline or execution errors and
differential mismatches are explicit failures.

## DXGI presentation

The D3D11 logical back buffer zero provides a controlling texture identity
across physical buffer rotations. GetBuffer admits the texture, resource,
device-child and IUnknown interfaces through that identity. An internal DXGI
surface lease keeps the chain alive while its texture or a view is referenced.
The public IDXGISurface tear-off on a D3D11 texture is unsupported. The
existing standalone synthetic DXGI surface path remains available for
Direct2D and other original fixtures.

Color writes flow through the live DXGI resource alias. Present publishes
the current frame and rotates the logical texture backing. A successful flip
unbinds render-target views of the presented back buffer; a test-only present
does not rotate or unbind. The native backend uses the existing
MetalGuestPresenter for headless frame upload, blit and readback. Graphics
and DXGI objects are synchronously released after their retained references
reach zero.

## Original fixtures and local evidence

The original `fixtures/pe/d3d11-dxbc/witness.c` is built with native ARM64
Clang and LLD as an unprotected PE32+ x86-64 guest. Its reproducible
structured-UAV shader uses a separate bias constant and input buffer.
The eight independently derived output words are
`[50, 51, 52, 52, 64, 58, 62, 61]`. Each of the two presented 8-by-8
frames is checked pixel by pixel. The first keeps the clear color on the
discarded left half and displays green/white on the right. A later red
triangle fails depth comparison behind the first. On the next physical back
buffer, the same logical texture produces a red right half with a fresh depth
clear. The guest also covers transfer and mapping failures, ranged copies,
shader/signature rejection, private data, identity and resource reference
counts, context reacquisition, conflict unbinding and test-only presentation.

The interpreter and ARM64 dynamic binary translator each passed at scheduler
quanta 1 and 64. All four combinations also passed on the native Metal path,
with the API and shader validation layers enabled. Separate original SM5
raster known-answer tests checked D24S8 depth/stencil preservation, scissor,
nontrivial alpha blending and channel masks, plus four point/linear
clamp/wrap cases. These are Class A local synthetic results on Apple M1 Max.
Independent static reviewers derived Win64 COM slot layouts and the shader
expected words and images from public documentation. Independent native
runtime reruns and maintainer acceptance remain pending. Windows and Xbox
hardware comparison and commercial game execution remain unsupported.

```sh
export CARGO_BUILD_JOBS=2
fixtures/pe/d3d11-dxbc/build.sh --check
cargo test --locked -p xenora-loader --test guest_d3d11_dxbc --test dxgi_swapchain_present
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-loader --features gpu-tests --test guest_d3d11_dxbc --test dxgi_swapchain_present -- --test-threads=1
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-dxbc --features gpu-tests -- --test-threads=1
```

Claim record: CLAIM-D3D11-DXBC-LOCAL.

## Public ABI sources

- [D3D11 device](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nn-d3d11-id3d11device) and [immediate context](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nn-d3d11-id3d11devicecontext)
- [D3D11CreateDevice](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdevice) and [D3D11CreateDeviceAndSwapChain](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-d3d11createdeviceandswapchain)
- [Public Microsoft Win32 metadata D3D11 header](https://github.com/microsoft/win32metadata/blob/main/generation/WinSDK/RecompiledIdlHeaders/um/d3d11.h) and [DXGI header](https://github.com/microsoft/win32metadata/blob/main/generation/WinSDK/RecompiledIdlHeaders/shared/dxgi.h)
- [D3D11.3 functional specification](https://microsoft.github.io/DirectX-Specs/d3d/archive/D3D11_3_FunctionalSpec.htm)
- [D3D11 shader assembly structured UAV declaration](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/dcl-uav-structured--sm5---asm-) and [structured store](https://learn.microsoft.com/en-us/windows/win32/direct3dhlsl/store-structured--sm5---asm-)
- [DXGI flip-model programming guidance](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-flip-model) and [DXGI 1.4 improvements](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-1-4-improvements)

The implementation and fixtures were authored from public specifications
and Xenora's original internal DXBC/Metal interfaces. No third-party emulator
source or restricted console material was imported.
