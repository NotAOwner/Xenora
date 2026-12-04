# TITAN static graphics scalar comparisons

Issue [#2758](https://github.com/ranveersoni98/Xenora/issues/2758), parent `7f650b7be304d0d12acd25b2c218be393af9a544`.

The normal vertex and pixel compiler now evaluates all 30 decoded scalar comparison forms within the known-SGPR straight-line graphics model: 12 signed and unsigned 32-bit SOPC conditions, two 64-bit equality conditions, four scalar bit tests and twelve SOPK compare-immediate conditions. Every comparison replaces SCC without requiring previous SCC or modifying its source SGPRs. Existing scalar select and conditional move operations consume the new flag.

Wide comparisons reconstruct a known 64-bit value from an initialized even SGPR pair in low/high dword order. Each half belongs to the existing s12–s105 temporary range, including the final pair s104:s105. Bit indices use the architectural five- or six-bit mask. Signed SOPK immediates sign-extend their 16-bit field, and unsigned forms zero-extend it. Decoder restrictions, reserved resource/special registers, unknown sources, stage-local state and the post-export boundary remain enforced.

Two independent reviewers derived the flags from the architectural contract and checked the new production arms, source preservation and all original fixture values. [AMD RDNA 2 guide 70648, sections 12.2 and 12.4](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf) (class B).

## Verification

Five original assembly bodies are used in separate vertex and pixel shaders. They exercise 76 explicit SCC results, 21 unchanged or conditionally moved scalar dwords, and five dynamic input controls per stage. The cases include both outcomes of all 30 forms, source0/source1 literal comparisons, inline comparisons, signed/unsigned boundaries, low-only and high-only wide inequality, pair self-comparison, wrapped and negative bit indices and the highest pair. The false/true comparison sequence feeds an existing conditional move. Each body preserves the exact dwords and renders green for input 0.25 and yellow for the deliberate mismatch at 0.5.

- Four new compiler tests passed, verifying all 30 forms in both stages and exact reserved/unknown source and high-half refusal cases. The valid inline SOPC instruction previously explicitly refused by the prior TITAN test now has an acceptance assertion for the newly supported behavior; all unrelated refusal assertions remain.
- Ten fixtures (6,084 bytes) freshly reproduced byte-for-byte by native ARM64 LLVM.
- All 20 native renders and 320 exact RGBA8 pixels (1,280 bytes) passed on Apple M1 Max with API and shader validation and abort on shader fault enabled (class A local synthetic readback).
- The previous scalar graphics suite also passed all 24 native renders, and all 25 existing translated-render tests passed.
- ISA, decoder, shader and CPU reference crates passed 285 tests (19 ignored). Strict focused Clippy, workspace format, shared fixture manifest, three fixture-publication tests, status/semantic checks, claims and dependencies passed. Native test and LLVM executables and framework linkage were inspected with `file`, `lipo -archs` and `otool -L`.

No graphics reference VM exists for these synthetic stage witnesses. The SCC and source-word expectations are independent literal answers tested by raw integer XOR/OR and native render output. No aggregate decoder/status promotion, compute change, guest runtime or shared changelog change. Scalar branches, EXEC writers and dynamically determined SGPR state remain future work. No Xbox hardware or game execution evidence is asserted. Logs: `/private/tmp/xenora-titan-graphics-compare/artifacts/titan/graphics-compare/`.
