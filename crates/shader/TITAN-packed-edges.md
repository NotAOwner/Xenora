# TITAN packed binary16 differential regressions

Baseline `8557fbc7e09f1f2ec39c6cc25c409384d69fc473` (main), issue [#2714](https://github.com/ranveersoni98/Xenora/issues/2714), part of [#526](https://github.com/ranveersoni98/Xenora/issues/526). Both shader compiler files are held by [#2692](https://github.com/ranveersoni98/Xenora/pull/2692) and [#2713](https://github.com/ranveersoni98/Xenora/pull/2713). The refreshed changed-file lists of these PRs and PHOENIX [#2481](https://github.com/ranveersoni98/Xenora/pull/2481) share none of the paths in this batch.

## Regression coverage

The reviewed registry still contains 542 declared decoded forms. The five packed FP16 instructions (`v_pk_add_f16`, `v_pk_mul_f16`, `v_pk_min_f16`, `v_pk_max_f16` and `v_pk_fma_f16`) already had a bounded compute and graphics implementation. This batch adds direct differential evidence for that existing implementation with 33 literal packed dword expectations.

- Finite rounding ties, signed zero, subnormal-to-normal boundaries, finite overflow and infinities in independent high and low binary16 halves.
- Fused multiply-add witnesses distinguish single rounding from separately rounded multiplication and addition, including cancellation of an intermediate overflow.
- Per-half selection, per-source negation, clamp and explicit destination aliases of each of the three source registers.
- Mixed 35-lane input across the Wave32 boundary.
- Eleven NaN-input or NaN-result cases that both CPU references refuse at the arithmetic instruction, including signaling NaN, a high-half NaN, a third-source NaN and an invalid result under clamp. Exact AMD packed NaN payload behavior remains unknown.
- Six malformed source-selection variants and two truncated instructions in compute, vertex and pixel compilation. The two CPU references also refuse the compute variants at the same instruction offset.

The 12 original vertex witnesses each contain one LLVM-assembled packed instruction and a move to the common result register. They source words from the actual vertex color buffer. The compute and pixel templates reuse the same operation and move bytes. The compute path checks the direct output dword against each literal expectation, including both CPU references. In the graphics stages the exact dword XOR difference is converted to a red channel. Every accepted case produces zero red, and changing the supplied expected word by one bit produces full red in a separate render for each stage. The latter controls exercise the failure path for both halves without depending on an arbitrary float representation of a packed result.

## Evidence and source distinction

Two independent read-only reviewers derived the numeric expectations before reading the implementation. They verified the original fixtures and identified additional alias, malformed selector and exceptional-value coverage, added in the final version. Their review found a discrepancy in the public RDNA 2 VOP3P encoding table. Table 86 labels the high-half selectors for SRC0 and SRC2 in the opposite order from actual native LLVM gfx1030 assembly. LLVM places SRC0 at bit 59, SRC1 at bit 60 and SRC2 at bit 14. The later public RDNA 4 ISA reference lists these same assignments. The asymmetric FMA high-selection case yields `0xc7004000` under the LLVM and Xenora mapping, and `0x45004000` under the literal RDNA 2 table mapping. The new test proves the existing Xenora interpretation and assembled byte agreement. The underlying AMD RDNA 2 hardware selector mapping has no direct hardware evidence here.

The numeric model uses pinned round-to-nearest-even and input/output denormal preservation. The packed min/max signed-zero anchors follow the IEEE ordering also documented for scalar half forms. Payload propagation and mode-dependent effects outside the synthetic contract remain outside the verified set. [AMD RDNA 2 document 70648, §§6.4, 6.5, 6.7, 12.10 and 13.3.6](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf). [AMD RDNA 4 ISA reference, p197](https://docs.amd.com/api/khub/documents/uQpkEvk3pv~kfAb2x~j4uw/content#page=197). [Public LLVM AMDGPU assembler encoding source](https://github.com/llvm/llvm-project/blob/main/llvm/lib/Target/AMDGPU/MCTargetDesc/AMDGPUMCCodeEmitter.cpp).

Host Apple M1 Max, macOS 27.2.1, `aarch64-apple-darwin`, LLVM 23.1.6. The test executable reports ARM64 via `file` and `lipo -archs`, and `otool -L` reports native Apple frameworks including Metal. All 14 checked-in fixture binaries match fresh LLVM extraction. The native API and shader validation logs explicitly report both layers enabled.

| Check | Result |
| --- | --- |
| `cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_packed_edges` | 4 passed, 0 failed, 1 native test ignored in this CPU run; 1,190 expected lane words per interpreter plus refusals |
| `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_packed_edges -- --ignored --exact native_packed_edges_match_in_compute_vertex_and_pixel_stages --nocapture --test-threads=1` | 1 passed; 34 compute readbacks, 1,190 words, 132 renders and 2,112 pixel comparisons including mismatch controls |
| `cargo clippy --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_packed_edges -- -D warnings` | Passed |
| `cargo fmt --all -- --check`, `git diff --check` | Passed |
| Reassemble with native `llvm-mc -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 -mattr=+wavefrontsize32 -I fixtures/rdna2/titan-packed-edges-fixtures -filetype=obj`, extract `.text` using native `llvm-objcopy -O binary --only-section=.text`, compare with `cmp` | All 14 passed |
| `scripts/audit/status.py --check` with Python 3.12 and `scripts/audit/dependencies.sh` | Passed |

The M1 Max readback is class A local synthetic evidence. The specification-derived expectations are class B evidence within the stated desktop architecture and numerical contracts. LLVM encoding comparison is class E. Independent release acceptance remains pending. There is no measured translation-performance change, Xbox hardware verification or commercial game execution from this batch.

## Integration

The shared fixture assembly list and stage-specific coverage records can include these witnesses once the relevant file owners coordinate integration. Until then the new originals have explicit standalone reassembly instructions. The batch leaves the shared changelog, Cargo.lock, generated documentation, decoder, references, production compiler, Metal backend and guest runtime untouched under the TITAN isolation rules.

## Isolated fixture directory

The original TITAN sources and checked-in binaries reside under `fixtures/rdna2/titan-packed-edges-fixtures/`. The repository’s central fixture manifest expects every direct `fixtures/rdna2/*.s`/`.bin` pair, so the dedicated subdirectory keeps the new fixtures independent of that shared list. The existing assembly audit is unchanged, and the original TITAN pairs retain the standalone native LLVM reassembly commands above.

After relocation, `PYTHONDONTWRITEBYTECODE=1 python3.12 -m unittest discover -s tests/audit -p test_assemble_fixture.py` passed all three unchanged fixture-publication audit tests. Fresh native LLVM assembly of every relocated binary matched the checked-in bytes. 4 CPU tests passed; the native test remained ignored in this CPU run. The path-only follow-up changes no shader instruction bytes, production semantics or numeric expectations.
