// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_pk_fma_f16 v4, v4, v5, v6 op_sel_hi:[1,0,0]
v_mov_b32_e32 v4, v4
.include "titan-packed-edges-vs-tail.inc"
