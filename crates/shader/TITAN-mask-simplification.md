# TITAN compute mask-selection simplification

Issue [#2750](https://github.com/ranveersoni98/Xenora/issues/2750), parent `0a057a8d311f8e75af8aeae481917e133351d1e4`.

The optional compute constant-fold and common-subexpression passes now simplify three pure SSA selections: static lane merges, run-time EXEC lane merges and wave-uniform branch joins. Equal constant dwords fold regardless of the predicate; equal canonical choices can reuse their common earlier value. Repeated selections are keyed by the exact rewritten SSA roots of their ordered choices and run-time mask, the literal static mask where applicable and the branch test for uniform joins. Separate constant definitions remain separate repeated-selection inputs, preserving the existing compiler regression for independent predicated writes. Ordinary vector unary/binary and integer ternary reuse retains its existing bit-equivalence rules.

The branch test chooses using the entire wave mask, while EXEC selects per lane. Branch-control annotations and mask-producing operations remain in the IR and retain their replay validation. The pre-pass verifier still rejects uninitialized predicated destinations and the post-lift sample uniformity gate remains before optimization. Mutable memory operations and their replay refusals are preserved.

Two independent reviewers derived these laws and all literal witness outputs from the documented Wave32 mask and branch contracts, then reviewed the final implementation and original fixtures. The earlier proposal to reuse repeated selections across separately defined same-bit constants was narrowed after the unchanged historical compiler test rejected it. The original test remains intact and passes. [AMD RDNA 2 guide 70648, sections 3.9, 12.3 and 12.5](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf)

## Verification

Four original Wave32 binaries exercise static lanes 0/31 and their complement, per-lane comparisons on input words, whole-wave uniform VCC joins and both EXEC branch polarities. Repeated writes sharing the same SSA choices, direct self-moves, reversed choices, different predicates, distinct NaN dwords and signed zeros are observed individually via 31 store selections. The inputs cover full/empty/mixed masks, lengths 1, 31, 32, 33, 65 and 97, lane 31 and the next wave's lane 0.

- Both CPU references matched 279 input/observation cases and 11,098 exact output words each. Three new headless cases passed, including exact IR removal/retention at instruction offsets and the verifier rejection offsets for an uninitialized destination and mutable-return replay.
- Native Metal matched 1,116 dispatches and 44,392 output words across all four optimizer configurations on Apple M1 Max, with API and shader validation and shader-fault abort enabled (class A local synthetic readback).
- ISA, decoder, shader and reference crates passed 277 active tests (19 ignored). The historical separate-merge test passes unchanged. All 20 targeted existing divergence, branches, carry and optimization cases passed, including five enabled native tests.
- Four fixture binaries (648 bytes) freshly reassembled byte-for-byte with native ARM64 LLVM. Strict focused Clippy, workspace format, fixture manifest, three fixture-publication tests, generated status/semantic checks, claims and dependency audits passed. Native binaries and framework dependencies passed `file`, `lipo -archs` and `otool -L`.
- A native comparison of the exact parent and final compiler with default options across 272 binary inputs produced identical full disassembly, IR, MSL, metadata and error records (218 accepted, 54 refused, 878,212 bytes).

## Generated source measurements

| Original fixture | Default MSL bytes | Fold | CSE | Combined |
| --- | ---: | ---: | ---: | ---: |
| Static partial EXEC | 1,208 | 1,165 | 997 | 1,006 |
| Run-time EXEC | 1,874 | 1,839 | 1,694 | 1,703 |
| Wave-uniform join | 1,525 | 1,517 | 1,454 | 1,463 |
| Opposite branch polarities | 1,147 | 1,147 | 1,046 | 1,046 |
| Total | 5,754 | 5,668 | 5,191 | 5,218 |

The first three fixtures each contain nine selection expressions by default, eight with equal-constant folding, and five with CSE or combined options. The polarity fixture retains one of three identical runtime merges and one of two equivalent EXECZ joins with CSE; its EXECNZ join stays distinct. The four CSE outputs are about 9.8% smaller in aggregate and retain all measured results. This establishes generated code-size reduction; GPU performance and translation-latency improvements were not measured.

No decoder registry, runtime bridge, graphics compiler or shared status/changelog changes. Aggregate opcode coverage remains unchanged. These are local synthetic workloads; game execution and Xbox hardware agreement remain unverified. Local logs: `/private/tmp/xenora-titan-mask-merge/artifacts/titan/mask-merge/`.
