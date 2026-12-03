# LDS binary32 exponent-gap regression and optimization trial

Operation TITAN, issue #2766. The production helper remains byte-identical to the parent. This batch adds a differential regression and a correctness-gated benchmark harness for the existing `ds_add_f32` and `ds_add_rtn_f32` synthetic round-to-nearest-even, subnormal-preserving contract.

## Exact boundaries

For a larger finite nonzero binary32 magnitude, upward spacing equals the unit in the last place. Downward spacing is half that at an exact power of two above the minimum normal. A smaller magnitude below half the relevant spacing cannot affect rounding. An effective exponent difference of at least 26 (`max(exponent_field, 1)`) is a sufficient strict identity condition in all sign and mantissa combinations. A difference of 25 is insufficient for opposite signs at an exact power of two. For example, `0x3f800000 + 0xb3000000` is the even tie and stays `0x3f800000`, but adding `0xb3000001` instead gives `0x3f7fffff`. The independently derived subnormal and overflow witnesses check the analogous endpoints.

Two independent reviewers derived the spacing rules, verified all sixteen literal anchors, and reviewed the final matrix, operand order and benchmark. The host native binary32 arithmetic oracle is separate from the integer-only Metal helper and implements the synthetic NaN precedence and opposite-infinity result explicitly. The three existing original fixtures reset the address before each of 24 atomic additions, return the old word, or return the updated word. Their marker permits independent operand-pair selection without duplicating fixtures.

## Verification

- The eighteen XOR masks and 3,072 dwords cover every exponent field, both signs and six mantissas. The literal threshold cases additionally check both operand orders, subnormal transitions, tie-to-even, signed zero and overflow. Existing zero/equal-magnitude tests cover simultaneous NaN priority.
- Two active CPU tests passed 165,984 output-word comparisons per reference. One native test is intentionally ignored in headless execution.
- Class A local synthetic readback: the restored production helper passed 210 explicitly enabled Metal launches and 181,644 exact word comparisons on Apple M1 Max, including 48 literal launches (both operand orders) and 162 matrix launches at group widths 32, 64 and 96. API and shader validation and abort on shader fault were enabled.
- Class A local synthetic readback: the two later candidates also passed the three existing native suites: 626,400 existing floating-add comparisons, 201,780 equal/adjacent comparisons and 140,384 zero tests, plus the new matrix. Their individual code and logs are retained locally.
- Debug and release strict focused Clippy, workspace format, fixture manifest and publication tests, status/semantic, claims and dependency checks passed.

## Rejected optimization experiments

Three candidates were evaluated separately against the exact parent helper. The first returns the larger operand after the magnitude sort when the effective exponent difference is at least 26. The second combines that condition with exact two-shift reconstruction of discarded bits. The third keeps the generic alignment but clamps the shift to 31 and reconstructs the discarded bits without a separate branch. The 27-bit extended significand makes the latter bound exact.

Each trial used two sources with a single exact helper substitution, four paired warmups and 30 alternating parent/candidate samples for each 4,096-lane workload. Each readback and both CPU references were checked against the independent oracle. Library and pipeline construction were excluded from the measured samples. The mixed workload contains 2,048 lanes on each side of the effective gap-26 threshold. The remaining controls use equal, adjacent, opposite adjacent and zero operands.

Class A exploratory local GPU timing observations on M1 Max, in microseconds:

| Candidate | Wide, same sign parent → candidate | Wide, opposite sign | Mixed or near threshold | Equal | Adjacent |
| --- | ---: | ---: | ---: | ---: | ---: |
| Gap guard | 71.875 → 67.000 | 74.062 → 67.208 | 71.396 → 74.750 (near) | 72.083 → 74.917 | 71.521 → 74.854 |
| Gap guard + reconstruction | 72.125 → 67.167 | 72.250 → 67.125 | 72.000 → 74.875 (mixed) | 71.958 → 74.208 | 59.708 → 61.250 |
| Reconstruction alone | 72.104 → 71.667 | 45.229 → 44.583 | 44.688 → 45.042 (mixed) | 38.708 → 38.771 | 71.646 → 71.625 |

All three final paired reruns also returned exact outputs, but background host activity and large timing variation were observed; this was an exploratory measurement, without an isolated idle-host performance claim. The mixed and adjacent controls showed no reliable improvement. The two gap guards introduced slower close/mixed workloads; the third variant had no consistent benefit. None meets the performance acceptance condition, so all production changes were discarded. The parent helper SHA-256 remains `c7f57246f11996ba7164b10cc33f46bccc163751051b685bbafdc726b1eca75b`.

Candidate source hashes: first `e661d58fd6b19dffa066415590b0d7104da643e901af98a43d4a08c7b4fd2d73`, second `bbde655d65382ca1a2ebb8d40c9c42fded973f890a3971b24e32a7b427d84e60`, third `ab9784792642fda9ae946c9374613a51f933a9f7b401d3f61a53c90464bf456c`. Raw paired samples and candidate files are in the local ignored `artifacts/titan/lds-gap/` directory. Future experiments can supply an alternative helper via `TITAN_LDS_CANDIDATE` and run the ignored `compare_exponent_gap_workloads` release test with Metal validation disabled on an idle host.

No production lowering, new decoded form, registry promotion or Xbox hardware claim is made.
