// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "setup.inc"
v_cmp_gt_u32_e32 vcc_lo, v1, v13
s_and_saveexec_b32 s12, vcc_lo
.include "select.inc"
s_mov_b32 exec_lo, s12
v_cmp_eq_u32_e32 vcc_lo, v1, v13
s_and_saveexec_b32 s12, vcc_lo
v_mov_b32_e32 v12, v5
s_mov_b32 exec_lo, s12
.include "store.inc"
