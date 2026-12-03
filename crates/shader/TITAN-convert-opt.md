# Exact binary32 and integer conversion folding

Operation TITAN, issue #2769. This batch changes the optional compute constant-folding pass for existing gfx1030 Wave32 operations. Default compilation and instruction decoding are unchanged.

## Contract

Eleven existing semantic operations now fold when their source is a known dword: signed and unsigned 32-bit integer to binary32, four unsigned-byte selectors, signed four-bit offset, binary32 to signed/unsigned 32-bit integer (truncate and saturate), signed floor, and signed nearest with ties toward positive infinity. The existing decoder admits nineteen distinct VOP1/VOP3 encodings of these operations. VOP3 signed/unsigned truncating conversions and the signed-nibble offset remain outside the decoder inventory; three original negative fixtures assert refusal at byte 8 before optimization in every mode.

Integer-to-float casts round to nearest even under the Rust language contract. Byte values and the signed nibble divided by 16 are exact. Float-to-integer casts truncate/saturate and map NaN to zero. For the signed floor and nearest variants, binary64 widening represents the binary32 input exactly. Adding 0.5 in binary64 before floor has sufficient precision throughout the signed conversion's non-saturating, rounding-sensitive interval. Tiny inputs outside that interval remain within the same integer interval; huge inputs saturate. No change to half conversions, binary32 arithmetic/rounding exclusions, masks, branch handling or dynamic Metal expressions.

Sources: [AMD RDNA 2 ISA guide §§6.4, 12.8](https://docs.amd.com/v/u/en-US/rdna2-shader-instruction-set-architecture), [Rust Reference numeric casts](https://doc.rust-lang.org/reference/expressions/operator-expr.html#numeric-cast).

## Verification

Two independent reviewers re-derived the integer rounding, signed nibble table, binary32 quotient/remainder and saturation rules, checked the literal anchors and reviewed the optimizer patch. The regression oracle uses integer normalization, quotient/remainder comparisons and a literal nibble table, independent of the production casts. The original fixtures cover both accepted encoding sizes, direct scalar/literal/inline sources, repeated source and alias chains, complementary static EXEC and partial waves, and unchanged half conversions. The existing six-form unit test's former no-fold assertion now requires the exact result dword for each newly supported operation; all its MSL template assertions and other non-folding assertions remain.

- Eight original LLVM gfx1030 binaries (568 bytes) reassembled byte-identically.
- 3,369 source patterns spanning every exponent field, both signs, directed mantissas, all byte/nibble values, tie boundaries, NaNs and infinities; 128,022 exact IR folded dwords across both folding modes.
- 852 independent CPU reference cases and 68,692 exact output words per interpreter. Four new active tests passed, one native test intentionally ignored by headless execution.
- All four optimization configurations passed 1,128 explicitly enabled native Metal dispatches and 272,488 exact output words on Apple M1 Max, with API validation, shader validation and abort on shader fault.
- The existing decoder/shader crate suites passed 188 active tests (16 ignored); five previous semantic suites passed 17 active headless tests (five ignored) and all five separately enabled native tests, including 153 prior conversion cases in 120 programs.
- Native architecture verified for the shader test executable, LLVM assembler/extractor and comparison tools using `file`, `lipo -archs` and `otool -L`. No new dependencies.
- Workspace format, strict shader/test Clippy, shared fixture manifest, three fixture-publication tests, generated status and semantic coverage checks, claims and dependency direction passed.
- Parent and candidate default compilation results are byte-identical across 299 original and repository binary fixtures (230 accepted, 69 refused; 1,006,394 comparison bytes).

## Translation size

| Witness | Baseline MSL bytes | Constant folds | Folds plus existing CSE |
| --- | ---: | ---: | ---: |
| Constant, 19 conversion encodings | 9,331 | 780 | 780 |
| Dynamic conversion and alias chain | 9,882 | 9,882 | 6,076 |
| Complementary EXEC | 1,497 | 531 | 531 |
| Half conversion control | 3,499 | 3,499 | 3,499 |

The constant witness is 91.6% smaller with the new folds. The dynamic CSE reduction is pre-existing behavior and remains verified. These are emitted-source sizes; GPU execution and translation latency were not measured for this batch.

The shared registry still reports 542 decoded/lowered forms; this batch does not add new decoder coverage or promote an evidence class. Shared changelog and status inventory updates require coordinated integration. This is synthetic host/Metal evidence, with no Xbox hardware or game execution claim.
