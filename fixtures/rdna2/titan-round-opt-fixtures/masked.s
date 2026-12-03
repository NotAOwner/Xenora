// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, lit(0xbf000000)
v_mov_b32_e32 v10, lit(0x12345678)
v_mov_b32_e32 v11, lit(0x87654321)
s_mov_b32 exec_lo, 0x80000001
v_rndne_f32_e32 v10, v1
s_mov_b32 exec_lo, 0x7ffffffe
v_rndne_f32_e64 v11, v1
s_mov_b32 exec_lo, -1
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
