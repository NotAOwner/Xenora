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
// The sample result is dead, but its coordinates and LOD must remain in MSL.
v_mov_b32_e32 v10, 0
v_xor_b32_e32 v8, v10, v2
v_mov_b32_e32 v9, v3
image_sample_l v[12:15], v[8:10], s[0:7], s[8:11] dmask:0xf dim:SQ_RSRC_IMG_2D
exp mrt0, v2, v3, v4, v5 done vm
s_endpgm
