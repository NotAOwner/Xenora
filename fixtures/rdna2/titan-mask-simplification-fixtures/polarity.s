// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "setup.inc"
v_cmp_gt_u32_e32 vcc_lo, v1, v13
s_and_saveexec_b32 s12, vcc_lo
s_cbranch_execz .Lfirst
v_mov_b32_e32 v8, v5
.Lfirst:
s_cbranch_execnz .Lsecond
v_mov_b32_e32 v9, v5
.Lsecond:
s_cbranch_execz .Lthird
v_mov_b32_e32 v10, v5
.Lthird:
s_mov_b32 exec_lo, s12
.include "store.inc"
