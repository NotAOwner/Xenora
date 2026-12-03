// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_mov_b32 s12, 0
s_cmpk_eq_u32 s12, 0
s_cbranch_scc0 join
v_mov_b32_e32 v4, 0
join:
.include "vertex-tail.inc"
