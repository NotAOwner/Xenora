// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_interp_p1_f32 v2, v0, attr0.x
v_interp_p2_f32 v2, v1, attr0.x
v_interp_p1_f32 v3, v0, attr0.y
v_interp_p2_f32 v3, v1, attr0.y
v_interp_p1_f32 v4, v0, attr0.z
v_interp_p2_f32 v4, v1, attr0.z
v_interp_p1_f32 v5, v0, attr0.w
v_interp_p2_f32 v5, v1, attr0.w
v_mov_b32_e32 v8, lit(0x00800000)
v_xor_b32_e32 v9, v8, v2
v_add3_u32 v10, v9, v3, v4
v_mov_b32_e32 v10, 0
// Live result aliases its old red input and toggles one exponent bit.
v_xor_b32_e32 v2, v8, v2
v_mov_b32_e32 v8, 0
// The two extra constants are live only through MRT1.
v_mov_b32_e32 v11, 1.0
v_mov_b32_e32 v12, 0
exp mrt0, v2, v3, v4, v5 vm
exp mrt1, v11, v12, v12, v11 done vm
s_endpgm
