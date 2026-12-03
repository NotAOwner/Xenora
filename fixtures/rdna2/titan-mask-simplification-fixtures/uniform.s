// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "setup.inc"
v_cmp_gt_u32_e32 vcc_lo, v1, v13
s_cbranch_vccz .Lfirst
.include "select.inc"
.Lfirst:
// Repeated wave-uniform join with the same mask and ordered choices.
s_cbranch_vccz .Lsecond
v_mov_b32_e32 v10, v5
.Lsecond:
// A new VCC value changes the whole-wave predicate.
v_cmp_eq_u32_e32 vcc_lo, v1, v13
s_cbranch_vccz .Lthird
v_mov_b32_e32 v12, v5
.Lthird:
.include "store.inc"
