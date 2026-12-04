# TITAN integer ternary constant folding and expression reuse

Issue [#2740](https://github.com/ranveersoni98/Xenora/issues/2740). Base `46504af3ad854e8a1ed690e8ec6d407799284bb4`, after the prior regression PRs merged. The graphics liveness PR #2738 subsequently merged on a disjoint source path.

The existing optional `fold_constants` and `eliminate_common_subexpressions` passes now accept all 17 integer `VectorTernary` forms. Folding evaluates only three known constant dwords. The evaluator masks shift/width fields, wraps unsigned arithmetic, sign-extends signed bitfield extraction, returns zero for byte alignment beyond the 64-bit concatenation, and orders signed/unsigned extrema exactly. The five floating ternary variants remain excluded. CSE's key includes the operation and all three canonical SSA values in their original order, including equivalent known constant bits. Raw operations can be reused across predication where operands are identical because lane merges are separate, retained operations. All verification, side-effecting operations, branch and mask handling, and default compilation remain unchanged.

Two independent static reviewers derived all 17 operand formulas and dynamic record anchors from the public guide, reviewed the evaluator and three-operand CSE map, and independently checked the complementary mask and distinct-constant reuse fixtures. The original constant witness reuses the previously independently derived 24 literal integer checks from TITAN's original graphics fixture. A new compute wrapper fixes the dynamic input to its expected bits and exposes the exact OR-of-XOR mismatch result to the output buffer. The independent test pins every folded literal at its original instruction offset. Each of 17 separate dynamic programs outputs four directly observed dwords from `[a,b,c,d]`, namely `[f(a,b,c), f(a,b,c), f(a,c,b), f(a,b,d)]`. Missing input components are zero and missing stores drop only unavailable components. The distinct same-bit constant witness yields `[a+3,a+3,(a<<1)|2,a+2]` modulo 2^32, isolating the operator and third-operand key. The masked witness uses complementary logical-lane masks and different initialized destinations; the raw arithmetic can be reused but all four lane merges must remain. Explicit binary32 and binary16 duplicate ternaries remain genuine floating operations under all four configurations.

The arithmetic follows AMD RDNA 2 guide 70648, sections 12.7, 12.12 and VOP3 encoding descriptions, the existing signed extraction and gfx1030 align-byte contract, and the documented synthetic Wave32 output and mask ABI (class B). [Public AMD guide](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf)

## Emitted MSL measurements

| Fixture set | Default MSL bytes | Optimized MSL bytes | Actual emitted operation change |
| --- | ---: | ---: | --- |
| 17 separate dynamic records, total | 40,111 | 39,293 (CSE) | 68 → 51 ternary expressions, 17 exact reuses |
| Original 24-constant witness | 6,406 | 4,001 (fold, with or without CSE) | 24 → 0 ternary expressions, exact `const.u32` at all 24 offsets |

Dynamic MSL decreases about 2.04% across the complete code for these short fixtures, while the constant witness decreases about 37.54%. This is a source-size and transformation measurement, not a GPU-time or host translation-speed claim.

## Verification

- All 21 original gfx1030 Wave32 binaries matched fresh native ARM64 LLVM 23.1.6 extraction (class E). The 17 separate programs use one original macro for their independent complete four-word output records.
- Three CPU test cases verify the actual instruction-offset folding and reuse shape, four retained mask merges, floating exclusions, bounds, ordered operand identity and different operator/third operand. Each CPU interpreter agreed on 135 program/input cases and 7,665 words. The native test ran all four existing option combinations, 540 dispatches and 30,660 exact Metal words, with API/shader validation and shader-fault abort on Apple M1 Max, macOS 27.2.1 (class A local synthetic readback).
- Relevant crate CPU tests passed 271 (19 ignored), existing ternary/control-flow/carry/buffer CPU cases passed 10 (4 ignored), and all four explicitly enabled native regression tests passed.
- Exact default-compiler comparison across 265 fixture binaries accepted 214 and refused 51 in both parent and candidate. Complete MSL, IR, disassembly, output metadata and error records matched byte-for-byte (863,388 bytes). The parent compute source trees match the exact base. The temporary comparison program and output logs are in ignored artifacts.
- Strict focused Clippy, workspace format, shared assembly manifest, three publication audit tests, status/semantic tables, claims and dependency-direction audits passed. ARM64 test, comparison and LLVM executables were checked using `file`, `lipo -archs` and `otool -L`.

```sh
cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_ternary_opt
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1 cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_ternary_opt -- --ignored --test-threads=1
```

Raw artifacts are under ignored `artifacts/titan/ternary-opt/`. No decoded-form or status-registry change, PHOENIX or guest runtime change, or Xbox/game-execution claim. Independent release acceptance is pending.
