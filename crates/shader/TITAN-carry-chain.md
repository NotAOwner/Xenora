# TITAN mixed two-limb carry and borrow regression

Issue [#2726](https://github.com/ranveersoni98/Xenora/issues/2726). Base `8557fbc7e09f1f2ec39c6cc25c409384d69fc473`.

The two original gfx1030 Wave32 fixtures combine mixed VOP2/VOP3 carry-in and carry-out arithmetic, aliasing low/high source and destination registers, lane-dependent EXEC, capture of the intermediate wave mask and restoration before the final wave mask snapshot. A disjoint shared-indexed four-word output record exposes both data limbs and both masks. Existing lowering is exercised without production changes or status promotion.

## Independent expectation

Each lane reads an input record `[L,H,S,unused]` at word `4*lane`. Missing words are zero. Active lanes are those with nonzero selector `S` under the saved full Wave32 EXEC. Inactive data limbs retain their loaded values; the preinitialized intermediate-mask destination retains `0x12345678`. Clear VCC before the chain.

The addition uses an e32 low carry and e64 high carry. The subtraction uses an e64 low borrow and e32 high reverse subtraction. Let `K=0xfffffffe80000001` and `N=(H<<32)|L`. The independent oracle uses unsigned 64-bit wrapping `N+K` or `N-K`, with whole-width carry or borrow. It separately computes the low-word flag from `L` and `0x80000001`. Each wave mask is the sum of active-lane flags shifted by the logical lane number modulo 32. The active intermediate-mask destination receives the complete low flag mask. Restore EXEC before the final-mask move; the fourth word receives the full final wave mask for every present lane. A partial final record drops only its unavailable store components. Entirely unbacked input records have a zero selector and cannot contribute either flag. Footprints `[4*lane,4*lane+4)` are disjoint over all 4,096 permitted lanes.

Both independent static derivations matched the four-record anchor arrays and the arithmetic/EXEC rules before examining implementation results. The guide's reverse-subtract destination equation and prose state `S1-S0-VCC`, while its printed flag expression conflicts with that order. The expected unsigned borrow follows the stated subtraction, consistent with the existing synthetic [vector carry contract](../../docs/shaders/vector-vcc.md). The test also pins a lane-31 and next-wave lane-0 anchor with both low and high flags set, plus the equality-then-borrow case in the high limb. Those masks are exactly `0x80000000` and `1` in successive waves. All-inactive cases, partial records and explicit edge dwords exercise preservation and wave isolation.

Sources are AMD RDNA 2 ISA guide 70648, sections 3.3, 3.9, 12.7 and 13.3 for documented semantics (class B), and Xenora's synthetic [runtime EXEC](../../docs/shaders/exec-divergence.md) and [shared output memory](../../docs/adr/0005-mubuf-shared-output-memory.md) contracts. [Public AMD guide](https://www.amd.com/content/dam/amd/en/documents/radeon-tech-docs/instruction-set-architectures/rdna2-shader-instruction-set-architecture.pdf)

## Verification

- Both 92-byte fixtures freshly assembled/disassembled with native ARM64 LLVM 23.1.6 for gfx1030 Wave32 and matched the checked-in bytes (class E).
- Both CPU interpreters matched independent known answers for 104 program/input cases (8,028 words each). Cases cover 17 lengths, three selector/input patterns and the explicit wave-boundary anchor for each arithmetic program.
- Both default compilation and combined constant folding/common subexpression elimination return `SharedIndexed`. All 208 native Metal dispatches matched 16,056 words on Apple M1 Max, macOS 27.2.1, with API and shader validation and shader-fault abort enabled (class A local synthetic readback).
- Focused strict Clippy, workspace format, existing assembly manifest and all three unchanged fixture-publication audit tests, status and semantic table checks, claims and dependency audits passed. Native test and LLVM binaries were checked using `file`, `lipo -archs` and `otool -L`.

```sh
cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_carry_chain
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_ABORT_ON_FAULT=1 cargo test --locked --target aarch64-apple-darwin -j 4 -p xenora-semantic-review --test titan_carry_chain -- --ignored --test-threads=1
```

The evidence covers the bounded synthetic Wave32 ABI and these exact instruction encodings. Independent release acceptance is pending. No Xbox hardware or commercial game execution is established.
