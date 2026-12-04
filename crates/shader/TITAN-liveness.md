# TITAN graphics SSA liveness and dead-write elimination

Issue [#2735](https://github.com/ranveersoni98/Xenora/issues/2735). Parent `61ffb7cfd118fdf859333b45778b61cc715ae634` after the integer ternary graphics merge.

The normal `compile_graphics` path now performs a single reverse walk of the verified stage SSA values. All position, parameter, color and depth export values are roots. Vertex input loads, interpolation pairs and actual sample expressions remain roots to preserve the source-level stage and sampled-resource interface. Every live operation marks its complete operands (including optional third packed operands and explicit LOD). Operands precede their users, so one reverse walk suffices. Dead pure declarations are omitted only from emitted MSL, with live value names, emission order, full diagnostic IR, disassembly, link verification, helper selection and precision pragmas preserved. The compute compiler and guest/runtime interface are untouched.

Both independent static reviewers reconstructed the original fixture's live and dead sets, then audited the full operation match, optional operands, roots, topological order, aliasing, and rejection behavior. They agreed on the exact live and dead assignments in both fixtures. The linked primary witness scales red by 0.5 in the vertex stage, then toggles one binary32 exponent bit via a live aliased XOR in the pixel stage. For red input 0.5, MRT0 is `[32,64,191,255]`; input 0.25 gives `[64,64,191,255]`. MRT1 is independently `[255,0,0,255]`. The unused-sample witness retains its original U/V/LOD computation and texture/sampler signature, but exports the unmodified varying, giving `[64,64,191,255]` and `[32,64,191,255]`. Metal may optimize an unused sample internally, so the evidence establishes source/interface preservation and rendering, not physical execution of that fetch.

The operations follow AMD RDNA 2 guide 70648 for VOP encodings, interpolation, explicit-level MIMG and exports, and the Metal Shading Language specification for typed value expressions, stage interfaces and sampler declarations (class B for documented contracts). [Public AMD guide](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf) [Metal Shading Language](https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf)

## Source-size reduction

An independently built native ARM64 comparison program used the previous and candidate shader libraries. The baseline source trees match the exact merged parent. Both linked fixture pairs produce byte-identical full IR and disassembly. MSL counts exclude helper internals and include the stage's `float tN` and `float4 tN` SSA declarations.

| Original linked pair | Parent MSL bytes | Candidate bytes | Parent assignments | Candidate assignments |
| --- | ---: | ---: | ---: | ---: |
| Two MRTs with overwritten/aliased pure writes | 2,076 | 1,572 (−24.28%) | 26 | 18 |
| Unused explicit-LOD sampled result | 1,907 | 1,562 (−18.09%) | 25 | 17 |

This measures generated source length and eliminated declarations. Metal's own optimizer may already remove those operations, and no GPU-time or library-compilation speedup is claimed. Helpers are conservatively retained when referenced by the original verified IR even if the only operations using them become dead.

## Verification

- Three original Wave32 gfx1030 assembly pairs (56, 92 and 64 bytes) match fresh native LLVM 23.1.6 extraction (class E).
- Six focused graphics tests establish exact retained and removed value names, unchanged diagnostic IR, all input/depth/MRT/sample roots, failure of an invalid dead VGPR or modified integer ternary, and linkage refusal for an unused interpolation slot. Relevant shader/decoder/ISA/reference CPU tests passed 277 with 19 ignored. The new acceptance target's sole native test was ignored in its CPU-only run.
- The new native acceptance test passed on Apple M1 Max, macOS 27.2.1, with API and shader validation and abort on shader fault enabled. Both exact parent and candidate generated MSL also ran in a standalone native comparison, four renders and 96 exact RGBA8 pixels per compiler (including both MRTs and sampled binding). All known answers matched (class A local synthetic readback).
- The existing translated-render target (25 tests), pixel sample LOD/mask targets (11 tests, including compiler-only controls) and the prior TITAN graphics native targets (2 tests) passed with Metal validation. Strict focused Clippy, workspace format, shared assembly manifest, three fixture-publication tests, status/semantic tables, claims and dependency checks passed. Native executables and LLVM tools passed ARM64 `file`, `lipo -archs` and `otool -L` checks.

```sh
cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-shader --test titan_graphics_liveness
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1 cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-acceptance --test titan_graphics_liveness -- --ignored --test-threads=1
```

Temporary comparison source and exact emitted MSL/IR/disassembly and native logs are under ignored `artifacts/titan/liveness/`. No decoded instruction or shared registry changes, PHOENIX changes, or Xbox hardware/game execution claim. Independent release acceptance remains pending.
