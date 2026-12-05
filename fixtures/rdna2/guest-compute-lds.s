// SPDX-License-Identifier: GPL-3.0-or-later
// Ordinary disjoint LDS stores, a group-wide loop of atomic adds and a
// cross-wave read of word zero. Group LDS must reset on every submission.
.text
s_buffer_load_dword s36, s[32:35], null
s_waitcnt lgkmcnt(0)
buffer_load_dword v3, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v6, 2
v_lshlrev_b32_e32 v6, v6, v1
ds_write_b32 v6, v3
s_waitcnt lgkmcnt(0)
s_barrier
v_mov_b32_e32 v4, 0
v_mov_b32_e32 v5, 1
.Lloop:
ds_add_u32 v4, v5
s_waitcnt lgkmcnt(0)
s_barrier
s_sub_u32 s36, s36, 1
s_cmp_eq_u32 s36, 0
s_cbranch_scc0 .Lloop
ds_read_b32 v7, v4
s_waitcnt lgkmcnt(0)
s_barrier
buffer_store_dword v7, v0, s[16:19], 0 idxen
s_waitcnt_vscnt null, 0
buffer_atomic_add v7, v4, s[20:23], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
