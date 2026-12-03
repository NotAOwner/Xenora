# TITAN LDS binary32 zero-identity optimization

Baseline `8557fbc7e09f1f2ec39c6cc25c409384d69fc473` (main), coordination issue [#2716](https://github.com/ranveersoni98/Xenora/issues/2716), part of [#526](https://github.com/ranveersoni98/Xenora/issues/526). The independently owned `crates/shader/src/lds_f32_add.metal` is included directly in the production compute MSL emitter. The refreshed changed-file lists of PHOENIX [#2481](https://github.com/ranveersoni98/Xenora/pull/2481) and shader PRs [#2692](https://github.com/ranveersoni98/Xenora/pull/2692), [#2713](https://github.com/ranveersoni98/Xenora/pull/2713) and [#2715](https://github.com/ranveersoni98/Xenora/pull/2715) have no overlapping paths.

## Implementation

The existing Wave32 `ds_add_f32` and `ds_add_rtn_f32` forms use integer binary32 addition within the LDS atomic compare-and-exchange loop. In the fixed round-to-nearest-even, subnormal-preserving synthetic contract, adding one signed zero to any nonzero finite value returns that value's exact bits. Two zeros produce a negative zero only when both are negative. The helper now uses the zero magnitude condition to bypass alignment, normalization and rounding for the single-zero case. NaN quieting/priority and infinity handling precede this fast path. The nonzero path, atomic retry logic and returning-old contract are unchanged. The two forms were both implemented before and remain implemented with the same bounded operands; the reviewed registry count remains 542.

Two independent read-only reviewers derived the identity, sign and special-value rules before checking the implementation and original fixtures. They verified the fast path and recommended direct returned-old and updated-word readbacks in addition to the combined XOR. All four binary witnesses use disjoint per-lane LDS word addresses inside each synthetic wave partition. The returning witness aliases the destination with the addend, executes the original wait sequence, and observes the old word, updated word and their XOR in distinct programs. It therefore cannot hide a correlated old/update mismatch in the XOR alone.

The test input covers all 256 binary32 exponent fields, both signs, five directed mantissas and additional literal signed-zero, subnormal, maximum finite, infinity and NaN payload anchors. Operand orders and signs are exercised independently. The expected values use an exact zero-identity rule, independent of the production alignment algorithm. The preexisting LDS addition regression covers nonzero inputs, ties, contention, both-NaN priority and malformed operands.

## Native correctness

Host Apple M1 Max, macOS 27.2.1, `aarch64-apple-darwin`. The debug and release executables are ARM64 according to `file` and `lipo -archs`; `otool -L` reports native Apple Metal, QuartzCore, Foundation and CoreFoundation framework linkage. The original static witness contains 48 disjoint atomic additions and is 664 bytes; the three returning-atomic witnesses are 104, 100 and 104 bytes. All four `.bin` files matched fresh native LLVM 23.1.6 assembly and extraction.

| Check | Result |
| --- | --- |
| `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_lds_zero -- --include-ignored --nocapture --test-threads=1` | 2 passed, 0 failed, 0 ignored. Each CPU reference checks 35,096 words. Native Metal checks 140,384 words over 152 launches, both validation layers enabled. |
| Same command using `--test data_share_float_add` | 4 passed, 0 failed, 0 ignored. 891 disjoint and 81 contended native launches, 626,400 word comparisons, both validation layers enabled. |
| `cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-shader` | 136 passed, 0 failed, 0 ignored |
| `cargo clippy --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_lds_zero -- -D warnings` and equivalent `--release` command | Passed in debug and release configurations |
| `cargo fmt --all -- --check`, `git diff --check`, `scripts/assemble-fixture.sh --check`, `scripts/audit/status.py --check` (Python 3.12), `scripts/audit/dependencies.sh` | Passed |
| Reassemble with native `llvm-mc -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 -mattr=+wavefrontsize32 -I fixtures/rdna2/titan-lds-zero-fixtures -filetype=obj`, extract `.text` with `llvm-objcopy -O binary --only-section=.text`, compare using `cmp` | Four original fixture byte matches |

## Correctness-gated timing

The benchmark substitutes the exact parent helper once into the same candidate-generated MSL. SHA-256 of the parent helper from the baseline revision is `3a4cce5fda9b3258b9c966d861b697b275a3ee1f58f6c0fa4f28699cd1ce5af1`; the candidate helper is `c7f57246f11996ba7164b10cc33f46bccc163751051b685bbafdc726b1eca75b`. The parent helper source was byte-compared against the Git object. The original 48-add fixture uses 4,096 per-lane input words, exact integer-valued binary32 normals 1–31, and either a zero addend or a +1.0 control addend. Both references and every warm-up and timed native readback match the independent known-answer words. Four warm-ups per variant precede each of 30 paired samples, alternating order in each pair. Timed samples require cache reuse with zero library and pipeline compilation time. Release build, both Metal validation environment variables unset, AC power, no observed thermal or performance warning, CPU idle snapshots of 86.71% and 85.8% immediately before the two runs. Exclusive device idleness was not independently measured.

| Workload / run | Parent GPU median | Candidate GPU median | Parent host median | Candidate host median |
| --- | ---: | ---: | ---: | ---: |
| Zero addend / 1 | 102.229 µs | 49.188 µs | 334.666 µs | 285.355 µs |
| Zero addend / 2 | 102.458 µs | 49.854 µs | 341.812 µs | 292.312 µs |
| Nonzero control / 1 | 132.000 µs | 115.437 µs | 364.959 µs | 346.896 µs |
| Nonzero control / 2 | 78.417 µs | 58.979 µs | 318.146 µs | 299.709 µs |

Both runs passed the single benchmark test. The zero-addend workload's median GPU command time decreased by about 51–52% in both measured runs. GPU timings refer to the whole Metal command buffer, including LDS atomics and memory operations. Host durations run through observed command completion and exclude final output copying. Variation in the nonzero control between runs illustrates the effect of host/device conditions; these medians apply to this synthetic workload and host, with no general shader or game-performance extrapolation. Translation and library compilation speed were not measured. Raw paired samples are emitted in the benchmark's log.

Reproduction on an idle native host, from the repository root with the parent helper copied into ignored artifacts:

```sh
mkdir -p artifacts/titan/lds
git show 8557fbc7e09f1f2ec39c6cc25c409384d69fc473:crates/shader/src/lds_f32_add.metal > artifacts/titan/lds/baseline.metal
shasum -a 256 artifacts/titan/lds/baseline.metal
env -u MTL_DEBUG_LAYER -u MTL_SHADER_VALIDATION TITAN_LDS_BASELINE="$PWD/artifacts/titan/lds/baseline.metal" \
  cargo test --locked --offline --release --target aarch64-apple-darwin -j 2 \
  -p xenora-semantic-review --test titan_lds_zero -- --ignored --exact \
  compare_baseline_and_candidate_zero_workloads --nocapture --test-threads=1
```

Class A local native synthetic readback and measurement on Apple M1 Max. The operand model is grounded in [AMD RDNA 2 document 70648, §§6.4 and 12.13](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf), with later public [AMD RDNA 4 chapter 13 §13.3](https://docs.amd.com/api/khub/documents/uQpkEvk3pv~kfAb2x~j4uw/content#page=167) supporting the synthetic NaN rule. LLVM encoding evidence is class E. Independent release acceptance, other Apple GPU generations, Xbox hardware and game execution remain unverified.

The shared fixture assembly list and changelog are deferred to coordinated integration. No changes in the guest runtime, decoder, references, shared compiler Rust files, Metal backend, Cargo.lock or generated documentation.

## Isolated fixture directory

The original TITAN sources and checked-in binaries reside under `fixtures/rdna2/titan-lds-zero-fixtures/`. The repository’s central fixture manifest expects every direct `fixtures/rdna2/*.s`/`.bin` pair, so the dedicated subdirectory keeps the new fixtures independent of that shared list. The existing assembly audit is unchanged, and the original TITAN pairs retain the standalone native LLVM reassembly commands above.

After relocation, `PYTHONDONTWRITEBYTECODE=1 python3.12 -m unittest discover -s tests/audit -p test_assemble_fixture.py` passed all three unchanged fixture-publication audit tests. Fresh native LLVM assembly of every relocated binary matched the checked-in bytes. 1 CPU differential test passed; the native test remained ignored in this CPU run. The path-only follow-up changes no shader instruction bytes, production semantics or numeric expectations.
