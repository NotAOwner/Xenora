// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_mov_b32 s12, 0
s_cmpk_eq_u32 s12, 0
s_cbranch_scc0 phase2
v_interp_p1_f32 v8, v0, attr0.x
phase2:
v_interp_p2_f32 v8, v1, attr0.x
v_interp_p1_f32 v9, v0, attr0.y
v_interp_p2_f32 v9, v1, attr0.y
v_interp_p1_f32 v10, v0, attr0.z
v_interp_p2_f32 v10, v1, attr0.z
v_interp_p1_f32 v11, v0, attr0.w
v_interp_p2_f32 v11, v1, attr0.w
exp mrt0, v8, v9, v10, v11 done vm
s_endpgm
