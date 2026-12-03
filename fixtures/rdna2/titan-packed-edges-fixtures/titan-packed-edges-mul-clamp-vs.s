// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Source 0 aliases the destination. Source and expected words come from buffer 1.
v_pk_mul_f16 v4, v4, v5 clamp
v_mov_b32_e32 v4, v4
.include "titan-packed-edges-vs-tail.inc"
