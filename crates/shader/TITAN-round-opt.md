# Exact binary32 rounding-to-integral folding

Operation TITAN, issue #2784. The optional compute constant-folding pass now evaluates four existing semantic operations, covering eight decoded VOP1/VOP3 encodings of `v_trunc_f32`, `v_floor_f32`, `v_ceil_f32` and `v_rndne_f32`.

## Contract

For non-NaN binary32 dwords, both signs of already integral values (including every finite magnitude at or above 2^23) and infinities pass through exactly. Other finite values widen exactly to binary64, round in the required direction or to nearest even, and return an exactly representable integral binary32 value. The original sign is preserved when the result is zero, including negative subnormals and negative half ties. The bounded CPU references refuse NaNs; all NaN dwords therefore remain in the existing Metal expression path instead of acquiring a new folded result. Existing source/modifier refusals, half conversions and other floating-point folding restrictions remain verified.

Sources: [AMD RDNA 2 ISA guide §§6.4, 12.8](https://docs.amd.com/v/u/en-US/rdna2-shader-instruction-set-architecture), [Rust binary64 primitive methods](https://doc.rust-lang.org/std/primitive.f64.html).

## Verification

Two independent reviewers re-derived the four rounding functions using integer quotient/remainder semantics and checked all 31 literal rows, the implementation, masks and fixtures. The test oracle uses integer normalization and exact comparisons with the half-unit remainder, independent of the production binary64 rounding procedures. The original programs cover both accepted encoding sizes, direct SGPR and literal inputs, alias chains, repeated expression keys, complementary static EXEC with partial waves, and unchanged half rounding. The four-form unit test's former no-fold assertion now verifies exact result words and explicitly retains NaN non-folding; its MSL template and unrelated assertions remain.

- Seven original LLVM gfx1030 binaries (380 bytes) reassembled byte-identically.
- 3,091 non-NaN source patterns spanning every finite exponent field, both signs, six directed fractions and both infinities. The two fold modes produced 49,456 exact IR dwords across eight encodings. Six signed quiet/signaling NaN patterns retain explicit CPU refusals and MSL operations.
- 271 CPU cases and 28,593 exact words per reference; four new headless tests passed, one native test ignored by headless execution. Two original modifier/inline operand refusal fixtures remain rejected before optimization.
- Class A local synthetic readback on Apple M1 Max: all four optimization configurations passed 1,084 explicitly enabled Metal dispatches and 114,372 exact output words with API and shader validation and abort on shader fault.
- Existing decoder/shader suites passed 192 active tests (16 ignored). Six previous focused semantic suites passed 23 active headless tests and all six separately enabled native tests, including 152 prior rounding cases in 65 programs.
- Workspace format, strict focused shader/test Clippy, fixture manifest, three publication tests, status, semantic coverage, claims and dependency direction passed. ARM64 executable architecture and linkage checked for native tests and LLVM tools.
- Parent and candidate default compiler output was byte-identical across 316 binaries (235 accepted, 81 refused; 1,026,126 comparison bytes).

## Translation size

| Witness | Baseline MSL bytes | Constant folds | Folds plus existing CSE |
| --- | ---: | ---: | ---: |
| Constant, eight rounding encodings | 3,551 | 473 | 473 |
| Dynamic rounding and alias chain | 4,414 | 4,414 | 2,172 |
| Complementary EXEC | 1,819 | 503 | 503 |
| Half rounding control | 1,959 | 1,959 | 1,959 |

The new folds reduce the constant witness by 86.7%. The dynamic CSE reduction is pre-existing and remains validated. GPU execution and translation latency were not measured. Decoder coverage and the aggregate registry remain unchanged; shared changelog/status integration requires coordination. The evidence covers synthetic host/Metal execution, with no Xbox hardware or game execution claim.
