// SPDX-License-Identifier: GPL-3.0-or-later
// Add four independent float4 offsets from b0 through b3 to position.
.text
s_buffer_load_dwordx4 s[44:47], s[28:31], 0x10
s_buffer_load_dwordx4 s[48:51], s[32:35], 0x20
s_buffer_load_dwordx4 s[52:55], s[36:39], 0x30
s_buffer_load_dwordx4 s[56:59], s[40:43], 0x40
s_waitcnt lgkmcnt(0)
v_add_f32_e32 v0, s44, v0
v_add_f32_e32 v1, s45, v1
v_add_f32_e32 v2, s46, v2
v_add_f32_e32 v3, s47, v3
v_add_f32_e32 v0, s48, v0
v_add_f32_e32 v1, s49, v1
v_add_f32_e32 v2, s50, v2
v_add_f32_e32 v3, s51, v3
v_add_f32_e32 v0, s52, v0
v_add_f32_e32 v1, s53, v1
v_add_f32_e32 v2, s54, v2
v_add_f32_e32 v3, s55, v3
v_add_f32_e32 v0, s56, v0
v_add_f32_e32 v1, s57, v1
v_add_f32_e32 v2, s58, v2
v_add_f32_e32 v3, s59, v3
exp pos0, v0, v1, v2, v3 done
s_endpgm
