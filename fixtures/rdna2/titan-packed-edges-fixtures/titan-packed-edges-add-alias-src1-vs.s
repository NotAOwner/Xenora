// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_pk_add_f16 v5, v4, v5
v_mov_b32_e32 v4, v5
.include "titan-packed-edges-vs-tail.inc"
