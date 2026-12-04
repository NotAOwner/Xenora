# TITAN equal-magnitude LDS binary32 addition regression

Issue [#2748](https://github.com/ranveersoni98/Xenora/issues/2748), parent `f8bba36104ff56b08b0c255e6cb01f352a5a9e48`.

## Independent exact answers

Under the existing synthetic binary32 round-to-nearest-even, subnormal-preserving LDS addition contract, equal finite magnitudes with opposite signs cancel to +0. Two equal nonzero magnitudes with the same sign double exactly, including subnormal-to-normal transition and signed overflow to infinity. Equal signed zeros preserve their common sign. NaN quieting and precedence and infinity handling occur before finite arithmetic.

Two reviewers independently derived the exponent and significand behavior before reviewing the candidate and new fixtures. The test oracle uses binary64 arithmetic for finite operands differing in exponent by at most one, which represents these exact sums before one binary32 rounding. Special-value expectations are derived separately from the existing documented synthetic contract. The 17 literal anchors include both signed zeros, the subnormal boundary, normal doubling, overflow, exact cancellation and NaN precedence. The selected pairs exercise all 256 exponent fields, both signs, seven directed mantissas and additional anchors. [AMD RDNA 2 guide 70648, sections 6.4 and 12.13](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf)

Three original LLVM gfx1030 fixtures use disjoint aligned per-lane LDS addresses. The non-returning fixture restores the original word before each of 24 atomic additions so every iteration sees the selected pair. Two returning fixtures alias the addend and destination while independently reading the old word and updated LDS word.

## Performance trial and decision

Two candidate MSL helpers replace the generic equal-magnitude alignment/rounding path with an exact finite shortcut. For equal finite magnitudes, opposite signs return zero; otherwise subnormals double by a one-bit shift, normal exponents increase by one, and exponent 254 produces signed infinity. The first candidate tested equality before the existing zero identity, using the equality branch for both signed zeros. The second retained the original zero identity and integrated the finite nonzero equality check after the existing magnitude-sort comparison. Both retained the original special-value precedence.

All benchmarks used the exact parent helper and one candidate in otherwise identical production MSL, 4,096 per-lane input words, four warm-ups per variant and 30 alternating paired samples. Each warm-up and timed sample was checked against the independently derived output; both CPU references also agreed. Pipeline and library times were zero in timed samples. Release runs had validation disabled and AC power. No thermal or performance warnings were recorded. CPU idle snapshots varied (approximately 57%–76%); exclusive GPU or host idleness was not established. GPU medians are whole command-buffer durations, including memory and LDS atomics. Host medians and all paired samples are recorded in the local logs.

Final reproducibility run (GPU median, microseconds):

| Workload | Parent A | Equality-first A | Parent B | Sort-guard B |
| --- | ---: | ---: | ---: | ---: |
| Equal same sign | 71.958 | 67.250 | 73.625 | 75.312 |
| Equal opposite signs | 70.458 | 67.167 | 70.292 | 73.854 |
| Unequal same sign, lower first | 71.063 | 76.042 | 70.896 | 77.375 |
| Unequal same sign, higher first | 71.000 | 76.000 | 70.917 | 79.625 |
| Unequal opposite signs, mixed order | 72.000 | 76.250 | 72.167 | 80.438 |
| Zero versus nonzero | 62.250 | 68.375 | 61.646 | 61.042 |

Earlier trials showed the same adverse control behavior. The equality-first variant reduced equal-case GPU medians by around 5%–7% while increasing the unequal and zero control medians by up to about 10%. The sort-guard variant improved neither equal workload consistently and increased unequal medians by as much as 12%. Both candidate shortcuts are rejected. The original helper remains byte-identical to the parent. The PR includes the independent regression and a manual benchmark that can compare an explicit candidate helper against the production helper.

Reproduce the manual benchmark with a candidate file, on a native idle host:

```sh
env -u MTL_DEBUG_LAYER -u MTL_SHADER_VALIDATION -u MTL_SHADER_VALIDATION_ABORT_ON_FAULT \
  TITAN_LDS_CANDIDATE=/absolute/path/to/candidate.metal \
  cargo test --locked --release --target aarch64-apple-darwin -j 2 \
  -p xenora-semantic-review --test titan_lds_equal -- \
  --ignored --exact compare_equal_and_unequal_magnitude_workloads --nocapture --test-threads=1
```

Exact source SHA-256 values for the trials:

- Production parent: `c7f57246f11996ba7164b10cc33f46bccc163751051b685bbafdc726b1eca75b`
- Equality-first: `2bb5a19537ec77f09293d7aa0fd4a76b7d7c3ca78331352cc3cdd4e2436f30ac`
- Sort-guard: `149b85190050f1bcf23eb668f76d098d8f15893cd8f0c9b8a2c5c3fac8e07f4a`

## Local verification

The final regression against the original production helper passes 65,805 exact words per CPU reference and 201,780 exact words across 225 native Metal launches on Apple M1 Max. The three new tests pass, with API and shader validation and shader-fault abort enabled for the native test. The first candidate also passed these same exact tests plus all four existing LDS floating-add tests and both prior zero-identity tests with native validation (1,124 existing launches and 766,784 word comparisons). Native debug and release executables are ARM64; the original three binaries (844 bytes) were assembled with ARM64 LLVM and independently byte-compared. Strict release Clippy, workspace format and the existing fixture/status/claims/dependency audits passed.

Class B documented instruction model and class A local synthetic GPU readback and timing. The result does not promote aggregate decoder coverage or hardware compatibility. No production shader, generated status, shared changelog, guest runtime or PHOENIX file changes. Local logs and exact rejected candidate sources: `/private/tmp/xenora-titan-lds-equal/artifacts/titan/lds-equal/`.
