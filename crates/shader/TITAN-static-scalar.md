# TITAN static scalar evaluation in graphics shaders

Issue [#2744](https://github.com/ranveersoni98/Xenora/issues/2744), parent `f8bba36104ff56b08b0c255e6cb01f352a5a9e48`.

The normal vertex and pixel stage lift now evaluates known 32-bit scalar general-purpose registers (SGPRs) and the scalar condition code (SCC). All 12 decoded non-EXEC SOP1 unary, 33 SOP2 integer and four SOPK immediate assignment operations are accepted in this bounded straight-line subset. Scalar inputs and required condition state must have been initialized within the same stage; carry, borrow, signed overflow and conditional selection flow through the existing scalar evaluators. A conditional move with false SCC leaves its destination unchanged, including an uninitialized destination. Texture/sampler descriptor registers s0–s11 and special registers remain reserved. The temporary domain is s12–s105, inclusive.

A known SGPR used by a vector move or a supported integer VOP2 SRC0 is materialized as the exact dword in the stage's SSA. The existing decoder admits direct SGPR SRC0 in 12 integer binary VOP2 forms; all are covered. Register-only reverse shifts and reverse subtraction now order their operands according to the instruction contract. Raw nonfinite dwords can be transported into integer operations; arbitrary nonfinite floating-point behavior has not been established by these tests. The existing finite immediate move policy and decoder bounds are preserved. EXEC writers, unknown SCC, scalar compare/control flow, unsupported operand encodings and operations after export are still refused.

Two independent reviewers derived the literal dwords and SCC values using the public AMD RDNA 2 instruction contracts before inspecting the production evaluator. They also reviewed the stage implementation, all original literal witnesses and the refusal tests. The reviewers identified opportunities to strengthen boundary coverage (full-width borrow, width-32 bitfield extraction, reverse shifts and pixel register reservations), all included in the final fixtures. [AMD RDNA 2 guide 70648](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf) (class B, documented architectural contracts).

## Verification

Six new independently authored assembly bodies are shared between original vertex and pixel programs. They compare 65 scalar results and their SCC values (130 dword comparisons), 19 explicit vector results and six actual input dwords across the six families in each stage. Exact XOR/OR witnesses render green for input 0.25 and yellow for a deliberate input mismatch of 0.5. All 12 shader binaries (8,152 bytes) are below the existing stage size bound and reproduced byte-for-byte with native ARM64 LLVM.

- Four new compiler tests passed, checking all 49 scalar forms in both stages, the 12 existing VOP2 direct SGPR domains and all three reverse shifts, unknown register/SCC refusals, stage separation, unsupported masks and branches, both reserved pixel VGPRs and post-export rejection.
- The ISA, decoder, shader and reference crate tests passed (281 passed, 19 ignored).
- On Apple M1 Max, the final native test passed all 24 renders and 384 exact RGBA8 pixels (1,536 bytes), including the 12 deliberate mismatch renders. Metal API validation, shader validation and abort on shader fault were enabled (class A, local synthetic GPU readback).
- All 25 existing translated-render tests passed with native validation. Focused strict Clippy, workspace formatting, fresh fixture reassembly, shared assembly manifest, three fixture-publication tests, status and semantic coverage checks, claims and dependencies passed. The native executable and LLVM tools were verified using `file`, `lipo -archs` and `otool -L`.
- No graphics reference VM exists for these stage programs. Scalar expected values come from the separate architectural derivations and are embedded as literal witness dwords. No Xbox hardware or game execution is asserted.

## Integration

This is 49 newly accepted decoded graphics-stage scalar forms and the direct known-SGPR operand domain for 12 previously supported integer VOP2 forms. No change to the aggregate opcode registry, compute lowering, generated status tables, runtime bridge or shared changelog. The latter are reserved by the TITAN ownership instructions; the campaign report tracks the graphics-specific evidence. Independent release acceptance is separate from this local validation.
