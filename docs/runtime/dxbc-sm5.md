# DXBC shader bytecode and D3DCompiler

Xenora includes an original reader for DirectX Bytecode (DXBC), a bounded
Shader Model 5.0 CPU interpreter and Metal Shading Language (MSL) translator,
and guest shader reflection and blob services. The implementation is isolated
in `xenora-dxbc` and `d3dcompiler_47.dll`. Native Metal execution uses the
existing trusted-source Metal primitives in integration tests. Guest
reflection is a CPU service and does not dispatch graphics work.

## Container and token decoding

The default container reader requires the magic, version, exact declared
extent, a bounded nonoverlapping chunk table and the 16-byte retail DXBC
checksum. It uses the RFC 1321 MD5 compression rounds with Microsoft's
special final block encoding over the bytes after the magic and hash.
The locked Rust `md-5` crate exposes standard finalization rather than the
custom compression state. An independent standard-padding test compares
Xenora's compression with that crate. The Python fixture assembler implements
the retail final block independently. A caller may explicitly disable checksum
verification for structural inspection, with all structural bounds still
enforced. The digest is a format integrity field.

The reader exposes bounded metadata for the legacy RDEF reflection records,
input/output and patch-constant signatures, STAT words and the SHDR/SHEX
version and instruction stream. RTS0 is exposed as its original chunk payload.
RDEF includes constant buffer names, variables, offsets, sizes, types and
resource bindings. The signature reader recognizes ISGN, OSGN, OSG5, PCSG
and the extended ISG1, OSG1 and PSG1 records. Known logical singleton parts
must be unique. Unknown parts remain opaque when rebuilding a container.

The decoder covers public SM4/SM5 instruction lengths, declaration payloads,
multiple operand indices including bounded relative indexing, component
masks and swizzles, scalar/vector immediates, modifiers and extended tokens.
It includes the documented float and integer ALU, structured control-flow,
raw/structured/typed resources, synchronization and atomic token forms.
Unsupported or inconsistent token encodings return a typed error with a
DWORD offset. Disassembly presents deterministic mnemonics, registers,
declarations, immediates and control information. The exact textual styling of
Microsoft's disassembler and the complete public shader corpus have not been
compared externally.

Sources for the binary fields and checksum are [Microsoft's public token
format](https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/Support/d3d12TokenizedProgramFormat.hpp),
[Microsoft's public retail hash algorithm](https://github.com/microsoft/DirectXShaderCompiler/blob/main/lib/DxilHash/DxilHash.cpp),
[LLVM DXContainer](https://llvm.org/docs/DirectX/DXContainer.html), and
[Microsoft's public DXBC part identifiers](https://github.com/microsoft/D3D12TranslationLayer/blob/master/DxbcParser/include/BlobContainer.h).
The legacy RDEF and STAT layouts have an incomplete public specification.
Original fixture metadata and field-level guest tests establish the admitted
profile. Wider compiler-produced reflection variants require additional
public-format evidence.

## Original CPU and Metal execution profile

The semantic verifier checks declarations, register references and masks,
structured block pairing, resource operands, shader stage and unsupported
controls. CPU execution additionally checks concrete input bounds, initialized
registers and shared memory, deterministic memory access, instruction counts,
loop bounds and output writes. Native source is generated for the bounded
profile and the caller must preflight the same input via the CPU interpreter
before submitting that trusted MSL to the existing Metal backend.

Compute uses one-dimensional full threadgroups of at most 256 threads,
up to 65,536 input and output words, 256 temporary registers and 8,192
threadgroup-shared memory (TGSM) words. There are at most 4,096 instructions
and steps per lane, 256 loop iterations per loop and 16,777,216 total CPU
steps. Shared memory accesses are checked by synchronization epoch, including
explicit initialization before reads or atomic operations. Group barriers
are admitted at uniform top-level positions. The original compute fixture
uses a four-thread group, a constant buffer (CBV), structured shader resource
view (SRV), raw unordered-access view (UAV), TGSM, a bounded loop,
conditional integer arithmetic, `atomic_iadd`, and memory plus threadgroup
synchronization.

The compute binding contract is intentionally small. Metal buffer 0 is the
immutable input word aperture: CBV b0 addresses groups of four words in that
aperture, structured t0 addresses one-word elements, and Metal buffer 1 is
the lane-owned output aperture. The generated dispatch checks grid and group
shape before resource access. Unsupported memory profiles are rejected.
Invalid concrete inputs must be rejected by CPU preflight before GPU submission.

The fixed raster profile accepts one vertex shader and one pixel shader,
a triangle of finite clip-space float4 positions, and a single RGBA8Unorm
target no larger than 512 by 512. Vertex output o0 is clip position and o1
is the varying consumed as pixel input v0. Metal vertex buffer 0 provides
positions. Vertex buffer 1 supplies three float4 values and serves as the
immutable b0 CBV aperture. The sampled path admits one float4 2D texture
and one point-clamp sampler, including `sample`, level-zero `sample_l`,
linear or perspective interpolation and conditional discard. The fragment
output is o0. The two original raster runs use independently derived texel
colors, including unequal clip-space W to test perspective interpolation.

GPU source generation is bounded to 64 KiB. The execution profile does not
include general SM4 execution, multiple resource slots, 3D threadgroups,
indexable temporaries, generalized UAV formats, returning atomics, comparison
sampling, full clipping/raster precision or arbitrary graphics pipelines.
The decoder can describe more token forms than the interpreter and translator
execute. Wider execution semantics remain research work. No Xbox or Windows
reference result has been demonstrated.

## Bound SM5 execution for D3D11

The original compute and one-triangle entry points retain the shared aperture
and fixtures described above. The additive bound entry points admit separate
constant, structured input and raw/structured output buffers, and triangle
lists with separate vertex constants, persistent color/depth snapshots,
viewport/scissor, depth comparison/write, culling, blending and point/linear
clamp/wrap sampling. Trusted MSL binds those distinct apertures; the loader
compares native readback with CPU preflight before committing guest resource
updates. See the [guest D3D11 runtime contract](d3d11-dxbc.md) for the admitted
formats, bounded semantics, local evidence and remaining research.

## Guest D3DCompiler interface

The public desktop `d3dcompiler_47.dll` services use guest memory and
reference-counted objects with original Win64 virtual method tables.

| Service | Admitted behavior |
| --- | --- |
| `D3DCreateBlob` | Allocates a bounded writable guest ID3DBlob, with QueryInterface, AddRef, Release, data pointer and size. |
| `D3DReflect` | Admits ID3D11ShaderReflection and ID3D12ShaderReflection. Returns shader data, constant buffers, variables and types, resource binding descriptors, signatures, threadgroup size and requirements through their public layouts. |
| `D3DDisassemble` | Produces the NUL-terminated deterministic SM4/SM5 text blob with optional comments and flags zero. |
| `D3DGetBlobPart` | Selects the public input/output/patch/all-signature and root-signature blob parts as rebuilt, checksummed DXBC containers. The admitted debug, PDB, private and debug-name parts return their recorded data. |
| `D3DStripShader` | Rebuilds DXBC and recalculates the retail checksum after removing requested reflection, debug, private or root-signature parts. |
| `D3DCompile`, `D3DCompile2`, `D3DCompileFromFile`, `D3DPreprocess` | Compile or preprocess the bounded clean-room HLSL subset documented in [the HLSL compiler contract](hlsl-compiler.md), including bounded VFS and guest `ID3DInclude` resolution. Unsupported targets still return E_NOTIMPL with an explicit error-message blob when requested. |

Child reflector objects and strings belong to their root reflector. An
out-of-range child lookup returns an invalid child sentinel whose GetDesc
reports E_INVALIDARG. Releasing the root releases the guest arena. Calling a saved method trampoline
with a retired address raises the admitted invalid-object response until the
address is reused. Dereferencing a released guest object can fault. The guest service checks pointer and
allocation bounds. Legacy STAT counters are either read from the admitted
prefix or derived from documented token categories. Advanced class/interface
reflection, exact counts of special compiler metadata, additional disassembly
flags and removal of compiler-specific test parts are unsupported. Microsoft documents the test
part identifiers for special compiler versions but does not specify their
legacy FourCC mapping in the reviewed public sources. The test-blob flag
succeeds when the container has only known ordinary parts, because there
are no test parts to remove. An opaque part makes that flag return E_NOTIMPL. The public D3D_BLOB_PART
enum has no RDEF or raw SHDR/SHEX selector. Inspect arbitrary named chunks
through the host container API. Older D3DCompiler DLL versions are not aliased.

Public ABI sources are [D3DCompiler](https://learn.microsoft.com/en-us/windows/win32/api/d3dcompiler/),
[blob part identifiers](https://learn.microsoft.com/en-us/windows/win32/api/d3dcompiler/ne-d3dcompiler-d3d_blob_part),
[strip flags](https://learn.microsoft.com/en-us/windows/win32/api/d3dcompiler/ne-d3dcompiler-d3dcompiler_strip_flags),
and [D3D12 shader reflection](https://learn.microsoft.com/en-us/windows/win32/api/d3d12shader/nn-d3d12shader-id3d12shaderreflection). The public [DirectX-Headers d3d12shader.h](https://github.com/microsoft/DirectX-Headers/blob/main/include/directx/d3d12shader.h) specifies the layout and vtable order, and the public [DXC reflection source](https://github.com/microsoft/DirectXShaderCompiler/blob/main/lib/HLSL/DxilContainerReflection.cpp) records the D3DCompiler 47 D3D11 reflection identifier.

## Original fixtures and evidence

`fixtures/dxbc/generate.py` assembles original SM5 token streams with
reflection and signatures and recreates their checksums. The compute
fixture also has a version 1 RTS0 payload and an opaque synthetic SDBG
chunk to exercise stripping. The latter is an original debug-part marker
and carries no compiler-produced symbol records. The freestanding PE32+
x86-64 witness embeds these same three files, queries both interface
versions, exercises blob creation, extraction, stripping, disassembly,
live bounded HLSL compilation and invalid inputs, and releases the owned objects.

```sh
python3 fixtures/dxbc/generate.py --check
fixtures/pe/d3dcompiler-dxbc/build.sh --check
cargo test --locked -p xenora-dxbc
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-dxbc --features gpu-tests -- --test-threads=1
cargo test --locked -p xenora-loader --test guest_d3dcompiler_dxbc --test guest_d3dcompiler_hlsl --test runtime_services
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked -p xenora-loader --features gpu-tests --test guest_d3dcompiler_hlsl -- --test-threads=1
```

The native compute and raster tests compare real Metal readback both to
the CPU interpreter and to independently calculated words and pixel colors.
Fourteen CPU tests passed, including the independent MD5 compression comparison, bitwise and truncation checks, explicit semantic refusals and metadata field witnesses. Both Metal tests passed locally on one Apple M1 Max with Metal API and
shader validation enabled, including the rerun after source review.
The original guest witness passed on the ARM64 dynamic binary translator
(DBT) and x86-64 interpreter at scheduler quanta 1 and 64. These are
synthetic local class A results. Independent maintainer acceptance is
pending, and there is no evidence of Xbox hardware, Windows reference
execution or commercial-game compatibility.
