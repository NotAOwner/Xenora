# TITAN perspective-correct explicit-LOD texture regression

Issue [#2723](https://github.com/ranveersoni98/Xenora/issues/2723). Base `8557fbc7e09f1f2ec39c6cc25c409384d69fc473`.

The original gfx1030 stage pair combines a position export, two parameter exports, vertex binary32 multiplication, matching pixel interpolation pairs and an explicit-level image sample. PARAM0 supplies U/V and PARAM1 supplies half the vertex Z as LOD and a separately interpolated alpha. `IMAGE_SAMPLE_L` uses `dmask:0xd`, packing the selected R, B and A texture channels into the same three VGPRs that supplied U, V and LOD. The fourth output channel preserves interpolated alpha from PARAM1.x. The stage pair exercises existing lowering and adds no production instruction form or status promotion.

## Independent expectation

The projected triangle has vertices `(-1,-1)`, `(3,-1)`, `(-1,3)`. For each center of a 4-by-4 target, with top-down row `y` and column `x`, the affine weights are `(16-b-c,b,c)/16`, where `b=2x+1`, `c=7-2y`. Each weight is divided by its clip W and the resulting weights are normalized. The test uses clip W triples `(1,2,4)` and `(2,4,1)`, vertex U/V/Z values `(-1,-1,0)`, `(5,-1/4,10)`, `(-1/4,6,8)`, and alpha `(1/8,3/8,7/8)`.

The nearest mip is selected from the perspective-interpolated LOD (vertex Z divided by two) and the sampler's integer LOD range. The normalized coordinates select texels using floor after scaling by that mip's extent. Clamp limits the texel index to the edge, wrap uses the extent's Euclidean remainder, and mirror reflects the remainder modulo twice the extent. Three sampler states cover clamp/clamp at LOD 0–2, wrap/mirror at LOD 0–1, and mirror/wrap at LOD 0. The texture's 4-by-4, 2-by-2 and 1-by-1 levels encode `k=32*level+4*y+x` as RGBA `[11+k,70+k,130+k,190+k]`. The fragment output is `[11+k,130+k,190+k,round(255*A)]` with `A` the independently interpolated alpha.

Two independent static derivations agreed on every texel ID in the six row-major matrices and both preserved-alpha matrices before inspecting the test oracle. All 96 selected samples have no exact texel or mip-selection tie. The smallest distance to a half-integer UNORM8 alpha rounding boundary across both geometries is `31/296` byte units. The CPU test checks the exact integer-rational oracle against those literal matrices; the native test compares the compiled MSL readback directly against the literal expected images. The graphics path has no reference VM entry point, so this is a specification-derived graphics oracle.

Sources are AMD RDNA 2 ISA guide 70648 for EXP, VINTRP and MIMG explicit LOD/dmask behavior, and the public Metal Shading Language and sampler specifications (class B for documented architectures). [AMD guide](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf) [Metal Shading Language](https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf) [Nearest mip filter](https://developer.apple.com/documentation/metal/mtlsamplermipfilter/nearest) [Sampler address modes](https://developer.apple.com/documentation/metal/mtlsampleraddressmode)

## Verification

- Native ARM64 LLVM 23.1.6 assembled the two original stages for gfx1030 Wave32. Fresh extraction matched both binaries, 40 vertex bytes and 52 pixel bytes (class E). The initial assembly using an unforced half-float operand selected an inline `+0.5` encoding; the decoder explicitly refused it. The final stage uses the supported `lit(0x3f000000)` literal encoding, as verified by disassembly. No decoder contract changed.
- Headless compiler and independent known-answer test passed for the 96 texel IDs and 96 alpha values. The compiler emits one actual texture sample and interpolation for both linked parameter slots.
- Six actual 4-by-4 native Metal renders matched all 96 RGBA8 pixels (384 bytes) on Apple M1 Max, macOS 27.2.1, with Metal API and shader validation and shader-fault abort enabled (class A local synthetic evidence).
- Focused strict Clippy, workspace formatting, shared fixture manifest, all three unchanged fixture-publication audit tests, status and semantic registry checks, claims and dependency audits passed. `file`, `lipo -archs` and `otool -L` confirmed the native test binary and LLVM dependencies are ARM64 and use system Metal.

```sh
cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-acceptance --test titan_perspective_sample
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1 cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-acceptance --test titan_perspective_sample -- --ignored --test-threads=1
```

The fixture stays within point-filtered 2D RGBA8, finite input and centered perspective interpolation. It establishes synthetic graphics behavior on the named Apple GPU only. Independent release acceptance is pending. Xenora has no Xbox hardware access and game execution remains unsupported absent a demonstrated game run.
