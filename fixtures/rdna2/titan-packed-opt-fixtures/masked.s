// SPDX-License-Identifier: GPL-3.0-or-later
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 0xffff0002
v_mov_b32_e32 v10, 0x12345678
v_mov_b32_e32 v11, 0x87654321
s_mov_b32 exec_lo, 0x80000001
v_pk_add_i16 v10, v1, v2
s_mov_b32 exec_lo, 0x7ffffffe
v_pk_add_i16 v11, v1, v2
s_mov_b32 exec_lo, -1
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
