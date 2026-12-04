// SPDX-License-Identifier: GPL-3.0-or-later
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_trunc_f32_e32 v10, v1
v_trunc_f32_e64 v30, v1
v_floor_f32_e32 v11, v1
v_floor_f32_e64 v31, v1
v_ceil_f32_e32 v12, v1
v_ceil_f32_e64 v32, v1
v_rndne_f32_e32 v13, v1
v_rndne_f32_e64 v33, v1
v_mov_b32_e32 v2, v1
v_rndne_f32_e32 v2, v2
v_trunc_f32_e64 v2, v2
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
