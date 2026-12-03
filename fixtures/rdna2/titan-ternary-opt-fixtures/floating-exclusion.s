// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Repeated pure floating ternaries remain outside both new integer passes.
v_mov_b32_e32 v1, lit(0x3f800000)
v_mov_b32_e32 v2, lit(0x40000000)
v_mov_b32_e32 v3, lit(0x40400000)
v_med3_f32 v4, v1, v2, v3
v_med3_f32 v5, v1, v2, v3
v_xor_b32_e32 v6, v4, v5
v_mov_b32_e32 v8, 0x3c00
v_mov_b32_e32 v9, 0x4000
v_mov_b32_e32 v10, 0x4200
v_min3_f16 v11, v8, v9, v10
v_min3_f16 v12, v8, v9, v10
v_xor_b32_e32 v13, v11, v12
v_or_b32_e32 v6, v6, v13
buffer_store_dword v6, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
