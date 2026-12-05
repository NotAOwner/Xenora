// SPDX-License-Identifier: GPL-3.0-or-later
// Row-major float4x4 MVP transform. The matrix is loaded from the synthetic
// b0 constant-buffer descriptor s[28:31]; v0-v3 are the input position and
// v4-v7 are passed through as param0 texture coordinates.
.text
s_buffer_load_dwordx4 s[44:47], s[28:31], 0x00
s_buffer_load_dwordx4 s[48:51], s[28:31], 0x10
s_buffer_load_dwordx4 s[52:55], s[28:31], 0x20
s_buffer_load_dwordx4 s[56:59], s[28:31], 0x30
s_waitcnt lgkmcnt(0)
v_mul_f32_e32 v8, s44, v0
v_mul_f32_e32 v9, s45, v1
v_add_f32_e32 v8, v8, v9
v_mul_f32_e32 v9, s46, v2
v_add_f32_e32 v8, v8, v9
v_mul_f32_e32 v9, s47, v3
v_add_f32_e32 v8, v8, v9
v_mul_f32_e32 v9, s48, v0
v_mul_f32_e32 v10, s49, v1
v_add_f32_e32 v9, v9, v10
v_mul_f32_e32 v10, s50, v2
v_add_f32_e32 v9, v9, v10
v_mul_f32_e32 v10, s51, v3
v_add_f32_e32 v9, v9, v10
v_mul_f32_e32 v10, s52, v0
v_mul_f32_e32 v11, s53, v1
v_add_f32_e32 v10, v10, v11
v_mul_f32_e32 v11, s54, v2
v_add_f32_e32 v10, v10, v11
v_mul_f32_e32 v11, s55, v3
v_add_f32_e32 v10, v10, v11
v_mul_f32_e32 v11, s56, v0
v_mul_f32_e32 v12, s57, v1
v_add_f32_e32 v11, v11, v12
v_mul_f32_e32 v12, s58, v2
v_add_f32_e32 v11, v11, v12
v_mul_f32_e32 v12, s59, v3
v_add_f32_e32 v11, v11, v12
exp pos0, v8, v9, v10, v11 done
exp param0, v4, v5, v6, v7
s_endpgm
