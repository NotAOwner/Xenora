# TITAN bounded loop and optimizer differential regressions

Baseline `8557fbc7e09f1f2ec39c6cc25c409384d69fc473` (main), issue [#2718](https://github.com/ranveersoni98/Xenora/issues/2718), part of [#526](https://github.com/ranveersoni98/Xenora/issues/526). The PHOENIX [#2481](https://github.com/ranveersoni98/Xenora/pull/2481) and open TITAN/MTBUF PR changed-file lists were inspected before work. The original fixture and test paths are disjoint; all production shader files remained held by active PRs. This batch adds cross-feature regression evidence for existing compiler behavior. The reviewed registry stays at 542 decoded forms.

## Original Wave32 program

`titan-flow-opt-loop.s` first computes duplicate constant sums and duplicate input-dependent XORs. An unsigned vector compare produces VCC; `s_and_saveexec_b32` forms a runtime EXEC mask and saves the original. A scalar counter controls a statically bounded loop with predicated wrapping vector writes, including a header branch that skips zero iterations. The subsequent EXECZ region uses a supported e64 integer add. The program restores EXEC and then performs a forward VCCZ region under the restored full mask before storing a result for every invocation.

For an active lane with input `x` and trip count `t`, the independently derived output is `((0xfffffff0 + 10t + 5 + (x XOR 5)) mod 2^32) XOR (x XOR 5)`. A zero-input lane produces `0xfffffff0` when another present lane in that wave is nonzero, otherwise `0xfffffff5`. This distinguishes predicated updates from the whole-wave branch after restoration, including an empty EXEC where scalar countdown still progresses. Two independent read-only reviewers derived the arithmetic and mask rules before examining the implementation and independently checked the 28 literal anchor words, instruction boundaries, and exact operand/branch order.

The native tests run four countdown values (0, 1, 3, 5) and eight original input patterns, including an all-zero wave, all-active values, mixed and separated waves, signed-bit boundary words, lane 31 and a separately active partial final wave. Four optimization settings run each case on three native group widths (32, 64, 96). Every output word is compared with the independent closed-form expectation; both CPU references also run the same fixture and inputs.

Three refusal controls apply under every optimization setting: a buffer store under runtime EXEC, a data-dependent backward branch, and a mutated branch that targets the second dword of a valid eight-byte VOP3 instruction. Compiler and CPU reference rejection offsets and diagnostics are asserted. The forward runtime-region allowlist still accepts e64 unsigned add but excludes its e32 encoding; the original valid fixture deliberately uses the admitted encoding inside its branches. Runtime-dependent loop counts, Wave64, and runtime-mask memory remain unsupported.

## Optimization evidence

The test checks the actual IR at the original instruction offsets. Constant folding creates the two literal `0x00000005` values at 0x20 and 0x24; CSE reuses the duplicate sum when folding is disabled and the repeated XOR at 0x2c in both CSE modes. The runtime merge and branch nodes remain present. This prevents disabled passes from falsely satisfying the semantic test simply by using the default path.

Observed generated lengths in bytes for the same original programs:

| Trips | Default IR/MSL | Fold only IR/MSL | CSE only IR/MSL | Both IR/MSL |
| ---: | ---: | ---: | ---: | ---: |
| 0 | 781 / 1109 | 799 / 1121 | 777 / 1099 | 797 / 1116 |
| 1 | 958 / 1288 | 982 / 1304 | 954 / 1278 | 980 / 1299 |
| 3 | 1388 / 1644 | 1412 / 1660 | 1384 / 1634 | 1410 / 1655 |
| 5 | 1818 / 2000 | 1842 / 2016 | 1814 / 1990 | 1840 / 2011 |

Existing CSE removes ten emitted MSL bytes in each case. Folding materializes constants explicitly and increases text size in this fixture. No pass implementation changed and no timing or general performance improvement is claimed.

## Verification

Apple M1 Max, macOS 27.2.1, `aarch64-apple-darwin`, LLVM 23.1.6. Native executable `file` and `lipo -archs` report ARM64; `otool -L` shows native Apple frameworks including Metal. All three fixture binaries matched fresh LLVM assembly/extraction (144, 44 and 52 bytes). The native log reports both API and GPU shader validation enabled.

| Check | Result |
| --- | --- |
| `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_flow_opt -- --include-ignored --nocapture --test-threads=1` | 5 passed, 0 failed, 0 ignored; 1,568 positive words per CPU reference, 384 native launches and 18,816 exact native words |
| `cargo clippy --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_flow_opt -- -D warnings` | Passed |
| `cargo fmt --all -- --check`, `git diff --check`, `scripts/audit/status.py --check` (Python 3.12), `scripts/audit/dependencies.sh` | Passed |
| Reassemble each original fixture with native `llvm-mc -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 -mattr=+wavefrontsize32 -filetype=obj`, extract `.text` using `llvm-objcopy -O binary --only-section=.text`, compare with `cmp` | All three passed |

The arithmetic and masks derive from [AMD RDNA 2 document 70648 §§3.3, 3.9, 12.3, 12.5 and 12.7](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf), class B desktop architecture evidence. Native M1 Max readback is class A local synthetic evidence; LLVM encoding checks class E. Independent release acceptance, real Xbox hardware and commercial game execution remain unverified.

The shared fixture assembly list and generated status/changelog will require coordinated integration. No production compiler, decoder, reference, GPU backend, guest runtime or shared documentation files were changed.

## Isolated fixture directory

The original TITAN sources and checked-in binaries reside under `fixtures/rdna2/titan-flow-opt-fixtures/`. The repository’s central fixture manifest expects every direct `fixtures/rdna2/*.s`/`.bin` pair, so the dedicated subdirectory keeps the new fixtures independent of that shared list. The existing assembly audit is unchanged, and the original TITAN pairs retain the standalone native LLVM reassembly commands above.

After relocation, `PYTHONDONTWRITEBYTECODE=1 python3.12 -m unittest discover -s tests/audit -p test_assemble_fixture.py` passed all three unchanged fixture-publication audit tests. Fresh native LLVM assembly of every relocated binary matched the checked-in bytes. 4 CPU tests passed; the native test remained ignored in this CPU run. The path-only follow-up changes no shader instruction bytes, production semantics or numeric expectations.
