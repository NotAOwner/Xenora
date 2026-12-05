// SPDX-License-Identifier: GPL-3.0-or-later
// Load independent RGBA values from b0 through b3. MRTZ exports 0.5.
// Slot b3 ends at byte 272, so a 256-byte bound view is too short.
.text
s_buffer_load_dwordx4 s[44:47], s[28:31], 0x00
s_buffer_load_dwordx4 s[48:51], s[32:35], 0x10
s_buffer_load_dwordx4 s[52:55], s[36:39], 0x20
s_buffer_load_dwordx4 s[56:59], s[40:43], 0x100
s_waitcnt lgkmcnt(0)
v_mov_b32_e32 v2, s44
v_mov_b32_e32 v3, s45
v_mov_b32_e32 v4, s46
v_mov_b32_e32 v5, s47
v_mov_b32_e32 v6, s48
v_mov_b32_e32 v7, s49
v_mov_b32_e32 v8, s50
v_mov_b32_e32 v9, s51
v_mov_b32_e32 v10, s52
v_mov_b32_e32 v11, s53
v_mov_b32_e32 v12, s54
v_mov_b32_e32 v13, s55
v_mov_b32_e32 v14, s56
v_mov_b32_e32 v15, s57
v_mov_b32_e32 v16, s58
v_mov_b32_e32 v17, s59
v_mov_b32_e32 v18, lit(0x3f000000)
v_mov_b32_e32 v19, 0
exp mrt0, v2, v3, v4, v5 vm
exp mrt1, v6, v7, v8, v9 vm
exp mrt2, v10, v11, v12, v13 vm
exp mrt3, v14, v15, v16, v17 vm
exp mrtz, v18, v19, v19, v19 done vm
s_endpgm
