// SPDX-License-Identifier: GPL-3.0-or-later
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 0x13579bdf
v_mov_b32_e32 v3, 0x2468ace0
v_xor_b32_e32 v4, v1, v2
v_xor_b32_e32 v5, v1, v3
v_mov_b32_e32 v6, 0x7fc00001
v_mov_b32_e32 v7, 0x7fc00001
v_mov_b32_e32 v8, v4
v_mov_b32_e32 v9, v4
v_mov_b32_e32 v10, v4
v_mov_b32_e32 v11, v5
v_mov_b32_e32 v12, v4
v_mov_b32_e32 v13, 0
v_mov_b32_e32 v14, 0
v_mov_b32_e32 v15, v1
