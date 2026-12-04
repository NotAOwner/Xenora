# Run-time lane-divergent EXEC in structured control flow

This page is the contract for the first dynamic execution-mask subset: EXEC
masks whose value depends on lane data, produced by the SOP1 EXEC-writing
forms and consumed by vector instructions, `s_mov_b32` restores and the
EXEC-testing branches. It extends [sop1-saveexec.md](sop1-saveexec.md), which
covers the forms' bit arithmetic, and [vector-compare.md](vector-compare.md),
whose section 6 covers run-time uniform branches. Everything here is derived
from the public AMD "RDNA 2" ISA guide only.

## Model

The compiler does not emit divergent SIMD control flow. As with lane-derived
VCC (vector-compare.md section 8), every value a wave observes is a pure
function of the dispatch input words: instructions are evaluated
unconditionally and each vector register write is a per-lane select between
the new value and the lane's previous value. A run-time EXEC mask is a
wave-uniform 32-bit value recomputed by every thread of the wave without any
cross-thread operation, exactly like a lane-derived VCC_LO. Divergence is
therefore observational, not structural: inactive lanes compute and discard.

## Producing a run-time EXEC

`s_and_saveexec_b32`, `s_or_saveexec_b32`, `s_xor_saveexec_b32` and the
mask-inversion form `s_andn1_saveexec_b32` accept a lane-derived VCC_LO as
their source while EXEC or VCC is run-time. The combination is wave-uniform
bit arithmetic on the two masks (guide 12.3): the destination SGPR receives
the previous EXEC_LO as a run-time wave-uniform value, EXEC_LO becomes the
combined mask, and SCC becomes a run-time wave uniform. The other eight
EXEC-writing forms keep their compile-time-only restriction in this subset. A
run-time EXEC may be restored by
`s_mov_b32 exec_lo, sD` when `sD` holds a saved run-time mask; the same move
with a compile-time source resolves EXEC statically as before.

## Consuming a run-time EXEC

- The integer vector instructions of the run-time-branch region contract
  (vector-compare.md section 6), the e32 unsigned add and bounded
  carry/select forms execute under a run-time EXEC. The narrower original
  structured branch-region allowlist still applies inside a region. Each write is
  predicated per lane: a lane whose EXEC bit is clear keeps its previous
  value, so the destination must be initialized before the mask first becomes
  run-time.
- Vector compares and carry-out forms produce lane masks under a run-time
  EXEC: the recomputation loop gates each lane with its bit of the
  recomputed mask, so inactive lanes contribute zero (guide 3.9).
- Vector and scalar memory, image samples, waits and nested run-time branches
  are refused under a run-time EXEC mask. Existing compile-time mask rules
  for those operations remain as documented in their memory contracts.
- Scalar instructions execute regardless of the mask (guide 3.3), but a
  scalar instruction that reads or writes a run-time EXEC or SCC value is
  limited to the forms above; arbitrary scalar arithmetic on run-time masks
  is refused.

## Branches on a run-time EXEC

`s_cbranch_execz` and `s_cbranch_execnz` test EXEC_LO as a whole, so they are
wave-uniform even when the mask is run-time. They share the structured-region
contract of run-time `s_cbranch_vccz`: forward targets only, the region holds
only the integer vector forms listed there, every written VGPR was initialized
before the branch, and the join selects each written VGPR per lane between
the two paths. `s_cbranch_execnz` enters the subset with the same rules; it
was not previously decoded.

## Loops

Bounded structured loops whose trip count is compile-time remain supported by
static unrolling. In addition, the compiler accepts a deliberately small
reducible run-time-loop subset when the backward branch forms one structured
`header -> body -> latch -> header` or do/while cycle:

- a uniform loop proves one SGPR countdown by exactly one per iteration and
  compares that same register against zero for `s_cbranch_scc0` control;
- a divergent Wave32 loop proves one VGPR countdown by exactly one per active
  iteration, recombines the lane compare through `s_and_saveexec_b32`, exits
  when EXEC is empty, and restores the saved surrounding mask exactly;
- forward if/else regions may be nested strictly inside the loop when their
  mask inversion uses the recognized saveexec form and their join is inside
  the same iteration;
- irreducible or overlapping backward ranges, branches into the middle of a
  structured region, counter overwrite/no-progress shapes, unsupported scalar
  mask arithmetic, memory or waits in a potentially divergent loop, and
  `s_barrier` in any runtime loop in this initial subset are verification
  failures rather than silent no-ops. Loop-carried VGPR state must be
  initialized before structured runtime control begins; a partial-EXEC write
  to a previously uninitialized register is refused instead of becoming an
  implicit zero in the mutable MSL register array.

This is a termination-proof subset, not general CFG reconstruction. The
uniform proof requires the counter compare that feeds the loop branch; the
divergent proof requires the single lane-wise countdown step, constant one and
zero registers, and recombination of the resulting VCC through
`s_and_saveexec_b32`. Metal lowering uses mutable per-lane state and
structured `while`/`do while` control flow. Vector writes remain predicated by
the lane-local EXEC bit, so inactive lanes preserve their values and cannot
write memory while inactive. The CPU references perform a structural
no-progress screen before execution; their one-million-instruction fuel
remains a backstop rather than the proof.

## Metal

A run-time EXEC or VCC mask lowers to the wave-recomputation loop of
vector-compare.md section 8, extended so the recomputation cone reaches
through the merge selects introduced by predicated writes. Mutable memory
results, including returning buffer atomics, cannot be replayed in that cone
and are refused before MSL emission. Predication itself
is a per-lane select on the lane's bit of the recomputed mask. No simd or
threadgroup primitive is used, and memory bounds behavior is unchanged.

## Verification

Expectations are derived lane by lane from the guide, including interleaved
active sets (alternating bits, boundary lanes, empty and full masks) and the
exact SCC value after each EXEC-writing form. Both CPU interpreters and
native Metal with shader validation run the same programs.

Local Apple M1 Max readback matched 29 guide-derived programs with Metal API
and shader validation enabled, including whole-wave masks reconstructed from
predicated constants, carry masks, restoration of a saved run-time mask,
loops carrying run-time masks, and the assembled static `s_cbranch_execnz`
fixture. The structured run-time-loop validation adds 15 Metal programs (15
passing cases in the same run): uniform while and do/while countdowns,
per-lane divergent countdowns at widths 32/64/100, and lane-and-iteration
if/else nested in a divergent loop. The same cases passed both CPU
interpreters. Controlled refusals include run-time-mask memory,
uninitialized destinations and loop-carried state, arbitrary scalar mask
operations, jumps into loop bodies, unstructured backward branches,
non-provable termination, memory or barriers in divergent loops and mutable
output-atomic recomputation. Independent acceptance remains pending.

LLVM three-way validation covered the assembled ten-instruction EXECNZ
fixture and a signed backward-branch encoding. The broader decoder fixture
comparison passed 2,397 instructions across 396 forms.
