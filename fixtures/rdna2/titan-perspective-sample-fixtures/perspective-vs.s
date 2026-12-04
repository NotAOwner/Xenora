// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Original PARAM0 coordinates; PARAM1 carries alpha and half the LOD input.
v_mov_b32_e32 v8, lit(0x3f000000)
v_mul_f32_e32 v9, v8, v6
exp pos0, v0, v1, v2, v3 done
exp param0, v4, v5, v6, v7
exp param1, v7, v4, v9, v5
s_endpgm
