// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_pk_fma_f16 v6, v4, v5, v6
v_mov_b32_e32 v4, v6
.include "titan-packed-edges-vs-tail.inc"
