// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v2, 2
v_lshlrev_b32_e32 v1, v2, v0
buffer_load_dword v4, v1, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
// Distinct constant SSA definitions with equal bits; the second add is reuse.
v_mov_b32_e32 v5, 1
v_mov_b32_e32 v6, 2
v_mov_b32_e32 v7, 1
v_mov_b32_e32 v8, 2
v_add3_u32 v12, v4, v5, v6
v_add3_u32 v13, v4, v7, v8
// Same inputs but a different operation must remain independent.
v_lshl_or_b32 v14, v4, v5, v6
// Same operation with a different third constant must also remain independent.
v_add3_u32 v15, v4, v5, v7
buffer_store_dwordx4 v[12:15], v1, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
