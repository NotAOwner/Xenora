# TITAN graphics integer binary translation

Baseline `8557fbc7e09f1f2ec39c6cc25c409384d69fc473` (main). Coordination issue [#2712](https://github.com/ranveersoni98/Xenora/issues/2712), part of the GPU implementation tracker [#526](https://github.com/ranveersoni98/Xenora/issues/526). The active PHOENIX pull request [#2481](https://github.com/ranveersoni98/Xenora/pull/2481) had no overlapping paths. The compute compiler file remains outside this batch while [#2692](https://github.com/ranveersoni98/Xenora/pull/2692) is open.

## Coverage change

The baseline `docs/status.toml` records 542 reviewed, decoded forms and a lowering description for each. Those records span compute and graphics and their bounded operand domains. They are neither complete ISA identification coverage nor evidence of support in both stages. The compute decoder and compiler already supported the 21 integer forms below, but the graphics lift refused them. The reviewed registry count remains 542 after this change.

| Decoded form group | Before (graphics) | After (graphics) |
| --- | ---: | ---: |
| Carry-free add, subtract and reverse subtract | 0/3 | 3/3 |
| Signed and unsigned minimum and maximum | 0/4 | 4/4 |
| Reverse logical and arithmetic shifts | 0/3 | 3/3 |
| AND, OR, XOR and XNOR | 0/4 | 4/4 |
| Signed and unsigned 24-bit low/high multiply | 0/4 | 4/4 |
| Full-width low, unsigned high and signed high multiply | 0/3 | 3/3 |
| Total | 0/21 | 21/21 |

Both vertex and pixel lift now use the existing per-lane integer MSL expression templates for the corresponding two-source VOP3 forms. The source-order metadata is applied before the expression for reverse subtract and reverse shifts. Sources are read before the destination is replaced, preserving aliases. The existing decoder's VGPR-only, clear-modifier and unused-SRC2-inline-zero rules still apply. Pixel VGPRs 0 and 1 remain reserved for interpolation. Uninitialized source registers and instructions after exports are refused.

## Evidence

The original source witnesses `../../fixtures/rdna2/titan-graphics-binary-fixtures/titan-graphics-binary-{vs,ps}.s` share `titan-graphics-binary-checks.inc`. Each has 37 independent literal dword expectations across the 21 forms. The cases exercise wraparound, subtraction ordering, signedness, shift counts 31/32/33, upper-byte truncation for 24-bit products, signed high products, and destination/source aliasing.

The witnesses OR the exact XOR differences and convert the result to a color. The native tests check every pixel in a 4×4 render for a zero difference. An altered dynamic source and an altered literal expectation each produce a nonzero red channel, verifying the failure path. The vertex witness takes one operand from the actual vertex color buffer. The pixel witness uses explicitly initialized VGPRs. Two independent read-only reviewers derived the instruction semantics and expected boundary words from AMD's guide before inspecting the candidate. Both identified the upper-byte coverage gap, which the final fixtures address. Both found no semantic defect in the candidate lift. Independent release acceptance is pending.

Host Apple M1 Max, macOS 27.2.1, `aarch64-apple-darwin`. LLVM 23.1.6 `llvm-mc` assembled the checked-in fixtures and `llvm-objcopy` extracted their text. Fresh extraction matched both binaries byte for byte (944-byte pixel and 948-byte vertex). The native test executable and assembler report ARM64 via `file` and `lipo -archs`; the test links Apple's Metal, QuartzCore, Foundation and CoreFoundation frameworks, libobjc and libSystem via `otool -L`.

| Check | Result |
| --- | --- |
| `cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-shader` | 140 passed, 0 failed, 0 ignored |
| `cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review` | 331 passed, 0 failed, 85 ignored (CPU run) |
| `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-semantic-review --test titan_graphics_binary -- --ignored --exact integer_vop3_graphics_known_answers_on_metal --nocapture --test-threads=1` | 1 passed, 4 renders and 64 pixel comparisons, both validation layers reported enabled |
| `MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 cargo test --locked --offline --target aarch64-apple-darwin -j 2 -p xenora-metal --features gpu-tests --test native_compute translated_ -- --test-threads=1` | 46 passed, 0 failed, 0 ignored, 89 filtered out; native regression |
| `cargo clippy --locked --offline --target aarch64-apple-darwin -j 2 --workspace --all-targets -- -D warnings` | Passed |
| `cargo fmt --all -- --check`, `git diff --check` | Passed |
| `scripts/assemble-fixture.sh --check` | Existing fixture manifest passed |
| Reassemble the two TITAN fixtures with `llvm-mc -triple=amdgcn-amd-amdhsa -mcpu=gfx1030 -mattr=+wavefrontsize32 -I fixtures/rdna2/titan-graphics-binary-fixtures -filetype=obj`, extract `.text` with `llvm-objcopy -O binary --only-section=.text`, compare with `cmp` | Both passed |
| `scripts/audit/status.py --check` (Python 3.12), `scripts/audit/claims.sh` (Python 3.12), `scripts/audit/dependencies.sh` | Passed; 41 claims checked, dependency direction checked for 6 graphics crates |

The native readbacks are class A evidence on one Apple M1 Max. AMD's public guide is class B architectural evidence for desktop RDNA 2. LLVM encoding agreement is class E software evidence. [AMD document 70648, §§12.7, 12.7.1, 12.12 and 13.3.4](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf). [Apple Metal Shading Language specification, §§2.23 and 3.1](https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf).

## Remaining work and integration

The implementation is scoped to the current full-execution synthetic graphics stage contract. Floating-point VOP3 arithmetic and integer ternary graphics lifting, dynamic EXEC/VCC, Wave64, branches, general scalar/memory operands, wider resource/texture forms and unsupported export variants require separate coverage and contracts. VOPD is outside the gfx1030 RDNA 2 target covered by AMD document 70648. No changes to compute IR optimization or translation performance were measured. No guest graphics integration, Xbox hardware verification or game execution has been demonstrated.

The isolated TITAN fixtures can be integrated into the shared fixture assembly list and the stage-specific coverage records after their owners coordinate the change. The shared changelog, generated documentation, runtime inventory and guest graphics implementation were intentionally excluded by the TITAN coordination scope.

## Isolated fixture directory

The original TITAN sources and checked-in binaries reside under `fixtures/rdna2/titan-graphics-binary-fixtures/`. The repository’s central fixture manifest expects every direct `fixtures/rdna2/*.s`/`.bin` pair, so the dedicated subdirectory keeps the new fixtures independent of that shared list. The existing assembly audit is unchanged, and the original TITAN pairs retain the standalone native LLVM reassembly commands above.

After relocation, `PYTHONDONTWRITEBYTECODE=1 python3.12 -m unittest discover -s tests/audit -p test_assemble_fixture.py` passed all three unchanged fixture-publication audit tests. Fresh native LLVM assembly of every relocated binary matched the checked-in bytes. 4 compiler tests passed; the native test target compiled and its GPU test remained ignored in this CPU run. The path-only follow-up changes no shader instruction bytes, production semantics or numeric expectations.
