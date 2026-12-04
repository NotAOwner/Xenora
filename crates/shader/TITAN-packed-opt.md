# TITAN integer packed VOP3P optimization

Issue [#2763](https://github.com/ranveersoni98/Xenora/issues/2763), parent `f7b1f8ae4ec40dbad33178987e0e6ab1e52a0b20`.

The optional compute constant-fold and common-subexpression passes now handle all 20 integer packed VOP3P forms: twelve binary halfword forms, two packed multiply-adds and six integer dot products. Half selectors independently choose each source half for each destination half. The evaluator widens the operands, applies signed/unsigned arithmetic, extrema or reverse shifts, and reduces the resulting half modulo 2^16 or saturates it when the supported CLAMP field is set. Dot products widen and sum matching signed or unsigned 16-, 8- or 4-bit lanes, add the full accumulator dword and reduce modulo 2^32.

The reuse key includes the packed operation, all ordered canonical SSA operands and both complete source-half selectors plus CLAMP for the packed binary and multiply-add forms. Dot products have validated default modifiers and include the complete accumulator operand. Existing predicated destination merges retain their own masks and old values. Packed binary16 operations remain outside the new passes. The normal decoder, verifier and default options are preserved.

Two independent reviewers derived and verified all 53 literal results, modifier behavior, dynamic observations and final optimizer keys. The separate test oracle uses exact integer/radix arithmetic; it shares no production instruction definitions or evaluators. [AMD RDNA 2 guide 70648, sections 6.5, 6.7, 12.10 and 13.3.6](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf) (class B).

## Local verification

Four original gfx1030 programs observe each output independently using the final store register. The constant witness checks all 20 forms, all 14 mixed half-selection per-half forms, all six allowed integer clamp forms, combined clamp-and-selection, signed saturation and shift edge cases and six extra mixed-lane dots. The dynamic witness tests 20 repeat pairs, separately defined equal-bit constants, different low/high selection, clamp, reversed operands, distinct MAD third operand and dot accumulator, and repeated modified selection. The masked witness retains opposite lane masks and different old bits. The floating witness retains all ten binary16 operations, with independent exact finite values.

- Four headless tests passed. Both CPU references matched 342 input/observation cases and 14,934 exact words each; all 53 folded values are asserted at their original instruction offsets. Malformed integer modifiers and uninitialized partial-EXEC writes refuse at their original offsets for every optimizer option.
- Native Metal matched 1,368 dispatches and 59,736 exact words across all four optimizer configurations, on Apple M1 Max with API and shader validation and abort on shader fault enabled (class A local synthetic readback).
- Relevant ISA, decoder, shader and reference crate tests passed 281 (19 ignored). All 28 previous focused packed, mask and ternary tests passed, including seven enabled native tests.
- Four new fixture binaries (1,160 bytes) freshly reassembled byte-identically using native ARM64 LLVM. Focused strict Clippy, formatting, existing fixture manifest, three fixture-publication tests, status/semantic checks, claims and dependencies passed. Native binaries and framework dependencies were inspected with `file`, `lipo -archs` and `otool -L`.
- Default output across 291 binary inputs stayed byte-identical between parent and candidate (225 accepted, 66 refused, 958,332 bytes of full disassembly, IR, MSL, metadata and errors).

## Generated code measurements

| Original witness | Default MSL bytes | Fold | CSE | Combined |
| --- | ---: | ---: | ---: | ---: |
| All integer forms and modifiers, constants | 10,870 | 1,956 | 10,870 | 1,956 |
| Dynamic packed expressions | 9,282 | 9,282 | 6,929 | 6,929 |
| Complementary static EXEC masks | 713 | 713 | 613 | 613 |
| Packed binary16 exclusion | 11,090 | 11,090 | 11,090 | 11,090 |

Constant source shrank by 82.0%, with all 53 target expressions folded to exact dwords. Dynamic CSE reduced 49 packed expressions to 27 and generated source to 6,929 bytes (25.4% reduction). The masked witness retained both merges while sharing one raw expression. The measurements establish generated source size, with independent native correctness. GPU runtime and host translation latency were not timed.

No aggregate decoder/status promotion or change to graphics lift, guest runtime, shared metadata or PHOENIX. Evidence is local synthetic execution on M1 Max. Xbox hardware and game execution remain unverified. Logs: `/private/tmp/xenora-titan-packed-optimizer/artifacts/titan/packed-opt/`.
