// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Source 0 aliases the destination. Source and expected words come from buffer 1.
v_pk_fma_f16 v4, v4, v5, v6 op_sel:[1,0,1] op_sel_hi:[0,1,0] neg_lo:[0,1,0] neg_hi:[0,0,1]
v_mov_b32_e32 v4, v4
.include "titan-packed-edges-vs-tail.inc"
