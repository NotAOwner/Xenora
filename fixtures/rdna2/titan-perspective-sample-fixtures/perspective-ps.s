// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Interpolate U/V from PARAM0; the LOD and preserved output alpha come from PARAM1.
v_interp_p1_f32 v2, v0, attr0.x
v_interp_p2_f32 v2, v1, attr0.x
v_interp_p1_f32 v3, v0, attr0.y
v_interp_p2_f32 v3, v1, attr0.y
v_interp_p1_f32 v4, v0, attr1.z
v_interp_p2_f32 v4, v1, attr1.z
v_interp_p1_f32 v5, v0, attr1.x
v_interp_p2_f32 v5, v1, attr1.x
// R, B, A pack into v2..v4, overwriting all three input operands.
image_sample_l v[2:4], v[2:4], s[0:7], s[8:11] dmask:0xd dim:SQ_RSRC_IMG_2D
exp mrt0, v2, v3, v4, v5 done vm
s_endpgm
