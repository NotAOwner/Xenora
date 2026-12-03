// SPDX-License-Identifier: GPL-3.0-or-later
// v4 holds the packed result; v7 is the independently supplied dword.
v_xor_b32_e32 v8, v4, v7
v_cvt_f32_u32_e32 v8, v8
v_mov_b32_e32 v9, 1.0
v_mov_b32_e32 v10, 0
exp pos0, v0, v1, v2, v3 done
exp param0, v8, v9, v10, v9
s_endpgm
