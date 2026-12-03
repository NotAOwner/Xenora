// SPDX-License-Identifier: GPL-3.0-or-later
// Test template: substitute literal words for v5/v6 and the VOP3P operation.
.text
buffer_load_dword v4, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v5, 0x12345678
v_mov_b32_e32 v6, 0x12345678
v_pk_add_f16 v4, v4, v5
v_mov_b32_e32 v4, v4
buffer_store_dword v4, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
