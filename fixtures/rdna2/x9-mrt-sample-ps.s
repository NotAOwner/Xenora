// SPDX-License-Identifier: GPL-3.0-or-later
// Sample interpolated param0.xy into MRT0; export a b1 float4 mask/ID into MRT1.
.text
s_buffer_load_dwordx4 s[44:47], s[32:35], 0x10
s_waitcnt lgkmcnt(0)
v_interp_p1_f32_e32 v2, v0, attr0.x
v_interp_p2_f32_e32 v2, v1, attr0.x
v_interp_p1_f32_e32 v3, v0, attr0.y
v_interp_p2_f32_e32 v3, v1, attr0.y
image_sample_lz v[4:7], v[2:3], s[0:7], s[8:11] dmask:0xf dim:SQ_RSRC_IMG_2D
s_waitcnt vmcnt(0)
v_mov_b32_e32 v8, s44
v_mov_b32_e32 v9, s45
v_mov_b32_e32 v10, s46
v_mov_b32_e32 v11, s47
exp mrt0, v4, v5, v6, v7 vm
exp mrt1, v8, v9, v10, v11 done vm
s_endpgm
