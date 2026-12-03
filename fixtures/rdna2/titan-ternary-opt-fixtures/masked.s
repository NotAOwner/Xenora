// SPDX-License-Identifier: GPL-3.0-or-later
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 1
v_mov_b32_e32 v3, 2
v_mov_b32_e32 v4, 0x12345678
v_mov_b32_e32 v5, 0x23456789
v_mov_b32_e32 v7, 0x3456789a
v_mov_b32_e32 v8, 0x456789ab
// The raw arithmetic is identical across complementary masks, but the
// predicated destination writes must preserve their distinct old values.
s_mov_b32 exec_lo, 0xaaaaaaab
v_add3_u32 v4, v1, v2, v3
v_add3_u32 v7, v2, v3, v2
s_mov_b32 exec_lo, 0x55555554
v_add3_u32 v5, v1, v2, v3
v_add3_u32 v8, v2, v3, v2
s_mov_b32 exec_lo, -1
v_xor_b32_e32 v6, v4, v5
v_xor_b32_e32 v9, v7, v8
v_xor_b32_e32 v6, v6, v9
buffer_store_dword v6, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
