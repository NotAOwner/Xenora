// SPDX-License-Identifier: GPL-3.0-or-later
// A patched known loop count and an independently patched expected sum.
s_mov_b32 s12, 0
s_mov_b32 s13, lit(3)
s_cmpk_eq_u32 s13, 0
s_cbranch_scc0 loop_body
s_branch loop_done
loop_body:
s_add_u32 s12, s12, 3
s_addk_i32 s13, -1
s_cmpk_eq_u32 s13, 0
s_cbranch_scc0 loop_body
loop_done:
// Final SCC is true even when the loop did not run. The conditional
// fallthrough and unconditional jump preserve the sentinel.
s_mov_b32 s14, 5
s_cbranch_scc0 unexpected
s_branch check
unexpected:
s_mov_b32 s14, 6
check:
s_cselect_b32 s15, 1, 0
// OR together independent raw-dword mismatches. A zero red channel means
// every checkpoint agrees; a nonzero mismatch clamps to red=255.
v_mov_b32_e32 v20, s12
v_mov_b32_e32 v21, lit(9)
v_xor_b32_e32 v23, v20, v21
v_mov_b32_e32 v20, s13
v_or_b32_e32 v23, v23, v20
v_mov_b32_e32 v20, s14
v_mov_b32_e32 v21, 5
v_xor_b32_e32 v22, v21, v20
v_or_b32_e32 v23, v23, v22
v_mov_b32_e32 v20, s15
v_mov_b32_e32 v21, 1
v_xor_b32_e32 v22, v21, v20
v_or_b32_e32 v23, v23, v22
v_mov_b32_e32 v21, 0x3e800000
v_xor_b32_e32 v22, v18, v21
v_or_b32_e32 v23, v23, v22
v_cvt_f32_u32_e32 v24, v23
v_mov_b32_e32 v25, 0x3f800000
v_mov_b32_e32 v26, 0
// A known branch may target the first element of the export suffix.
s_branch exports
s_mov_b32 s14, 17
exports:
