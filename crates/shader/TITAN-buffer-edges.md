# TITAN shared-indexed buffer regression

Issue [#2720](https://github.com/ranveersoni98/Xenora/issues/2720). Base `8557fbc7e09f1f2ec39c6cc25c409384d69fc473`.

The original `mixed-returning.s` fixture exercises a multiword load with an aliased address and destination register, returning buffer add and compare-and-swap, and a multiword store. It uses the existing full Wave32 synthetic shared-indexed memory contract and the declared `SharedIndexed` compute output binding. No production lowering or status row changes in this batch.

## Independent expectation

Each lane addresses the eight-word output record at `b = 8 * lane`. The load takes the address from `v4` before replacing `v[4:7]` with input words `A = I[b+4]`, `B = I[b+5]`, `C = I[b+6]` and `D = I[b+7]`. Missing input words are zero. The output begins zeroed. Returning add at `b+4` writes `A` and returns old zero to `v4`; returning compare-and-swap at `b+5` writes `C` only when `D == 0`, returns old zero to `v6` and preserves `v7 = D`. An out-of-bounds atomic also returns zero. The normal store writes four words using two nonzero XOR witnesses for the old-value destinations.

The expected record is `[0x12345678, B, 0x87654321, D, A, if D == 0 { C } else { 0 }, 0, 0]`, truncated to the available output length. The three write footprints are `[b,b+4)`, `{b+4}` and `{b+5}`. They remain disjoint across all 4,096 dispatch lanes with the largest index 32,765. This keeps the experiment within the deterministic synthetic ABI. With a seven-word final record, the compare operand is missing and becomes zero, so a present compare-and-swap destination receives `C`.

Two separate reviewers derived the record and tail cases from the public specification and fixture assembly independently of the compiler and CPU reference outputs. Both matched the expectation, including preservation of the second compare-and-swap VGPR. One suggested preserving literal input edge words, which the first pattern now does. The second pattern mixes words with the global index. The disjoint-footprint and zero-initialization contract restricts every old value to zero, so this fixture cannot establish behavior for a nonzero pre-operation word or contending atomics.

Sources for the architectural operation and return semantics are AMD RDNA 2 ISA guide 70648, sections 8.1.10 and 12.14 (class B), and Xenora's synthetic [ADR 0005](../../docs/adr/0005-mubuf-shared-output-memory.md) and [buffer contract](../../docs/shaders/buffer-memory.md). [Public AMD guide](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf)

## Verification

- The 112-byte fixture assembled and disassembled with native ARM64 LLVM 23.1.6 for gfx1030 Wave32. Fresh extraction matched every checked-in byte (class E).
- Both CPU interpreters agreed with independent known answers at all 24 lengths and two patterns (48 cases and 5,328 words each). Both default and combined constant folding/common subexpression elimination compilation returned `SharedIndexed`.
- Native Metal matched 10,656 words over 96 dispatches, covering both compiler configurations, on Apple M1 Max, macOS 27.2.1, with API and shader validation and shader-fault abort enabled (class A local readback). The first default-sandbox run could not acquire a device; the authorized native host rerun passed. The final input-pattern revision also passed.
- Strict focused Clippy, workspace formatting, fixture manifest, three unchanged fixture-publication audit tests, status and semantic tables, claims and dependency audits passed. The test binary and LLVM executables are ARM64; dynamic library checks show native system Metal and LLVM dependencies.

The test requires a native Metal device for the ignored Metal case. CPU and GPU commands follow.

```sh
cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_buffer_edges
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1 cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_buffer_edges -- --ignored --test-threads=1
```

The shared existing MUBUF test harness has a separate output-fill issue tracked on #526. This isolated case exercises the correct declared binding without editing that harness. The evidence is synthetic local validation, with independent release acceptance pending. Xbox hardware has not been tested and commercial game execution remains unsupported.
