# Static scalar control flow in graphics translation

Operation TITAN, issue #2782. The vertex and pixel lifters now resolve the existing decoded `s_branch` and `s_cbranch_scc0` instructions against stage-local scalar values, including bounded scalar-only backward loops. This adds two graphics-stage forms without changing decoding or the aggregate opcode registry.

## Contract

The decoder checks every encoded target against the original instruction boundaries. The graphics verifier admits unconditional branches and SCC-zero branches before the first export, targeting only that pre-export region or the first export. Both taken and untaken encoded edges are checked. A forward edge can skip supported scalar/control instructions with valid operand shapes; a backward edge can revisit only such instructions. Reserved scalar registers, special/EXEC operations, vector operations, interpolation phases and termination cannot be crossed. Initialization of otherwise legal scalar sources is checked on the executed path. SCC is read only for the conditional branch; it must be known and is not shared between stages.

A forward target at the start of an adjacent matching interpolation pair is allowed. Targeting the second phase is refused. The indexed lifter consumes the matching pair together, preserves the existing vertex/pixel export order and final termination checks, and uses a 65,536-visit lifting budget to refuse nonterminating loops. The branch decisions are known during translation and introduce no runtime Metal branch. EXEC/VCC branches, runtime-dependent branching, divergent graphics execution and Wave64 remain outside this domain.

Source: [AMD RDNA 2 ISA guide, SOPP control flow and instruction encodings](https://docs.amd.com/v/u/en-US/rdna2-shader-instruction-set-architecture).

## Verification

Two independent reviewers re-derived the branch target arithmetic, SCC rules, loop invariants, literal answers and refusal offsets, then audited the production patch and test fixtures. The original positive vertex and pixel programs initialize a counter, add three for each bounded loop iteration, retain a sentinel across forward branches, and materialize the final accumulator, zero counter, sentinel and SCC-selected one. A branch to the first interpolation phase skips a structurally valid scalar instruction with uninitialized operands; because the instruction is never executed it does not read those operands. Another branch targets the first export. The program compares the four scalar checkpoints as raw dwords and also checks a dynamic stage input.

- Twenty-three original LLVM gfx1030 binaries (1,012 bytes) reassembled byte-identically. Two are positive stage programs; the other 21 witness malformed or unsupported control flow, including untaken invalid edges, skipped reserved operands, literal/EOF/out-of-stream targets, unknown SCC, nontermination and executed-path initialization.
- Four new active compiler tests passed. Both stage lifters materialize the independent literal results for trip counts 0, 1, 3, 7 and 100 (40 exact scalar dwords). A previously legal-branch refusal assertion was changed to require exact unchanged MSL for a zero-displacement branch; all other historic refusal assertions remain.
- Class A local synthetic native readback on Apple M1 Max: 18 Metal renders and 288 exact RGBA8 pixels across both stages, with API/shader validation and abort on shader fault. Cases include zero/one/multiple trips, a changed input and a deliberately wrong expected accumulator.
- The decoder, ISA, reference and shader crate suites passed 289 active tests (19 ignored). Six prior focused native tests and 25 existing translated-render tests passed.
- Existing parent and candidate compilation results were byte-identical across all 1,216 combinations of 32 previously published vertex binaries and 38 pixel binaries (882 accepted, 334 refused; 21,118,366 comparison bytes). This comparison uses the current main baseline before this feature, whose graphics source is identical to the branch parent. Native executable/tool architecture and linkage were verified for ARM64.
- Workspace format, strict focused Clippy, shared fixture manifest, three fixture-publication tests, generated status and semantic coverage, claims and dependency direction passed.

The aggregate registry reports 542 decoded/lowered forms before and after this change. The new behavior is bounded static graphics translation; runtime execution-mask and reconvergence support require separate work. This local synthetic evidence establishes neither Xbox hardware behavior nor game execution. Shared changelog/status and runtime bridge integration require coordination.
