// SPDX-License-Identifier: GPL-3.0-or-later
// Original synthetic guest compute kernel. b0[0] selects the runtime loop
// count. Four SRV banks contribute to the per-lane sum, LDS produces a
// whole-threadgroup reduction, and two UAV banks use integer atomic adds.
.text
s_buffer_load_dword s36, s[32:35], null
s_waitcnt lgkmcnt(0)
buffer_load_dword v3, v0, s[0:3], 0 idxen
buffer_load_dword v4, v0, s[4:7], 0 idxen
buffer_load_dword v5, v0, s[8:11], 0 idxen
buffer_load_dword v6, v0, s[12:15], 0 idxen
s_waitcnt vmcnt(0)
v_add_nc_u32_e32 v7, v3, v4
v_add_nc_u32_e32 v7, v7, v5
v_add_nc_u32_e32 v7, v7, v6
v_mov_b32_e32 v8, 0
.Lloop:
v_add_nc_u32_e32 v8, v8, v7
s_sub_u32 s36, s36, 1
s_cmp_eq_u32 s36, 0
s_cbranch_scc0 .Lloop
v_mov_b32_e32 v9, 0
ds_add_u32 v9, v8
s_waitcnt lgkmcnt(0)
s_barrier
ds_read_b32 v10, v9
s_waitcnt lgkmcnt(0)
s_barrier
buffer_store_dword v10, v0, s[16:19], 0 idxen
buffer_atomic_add v8, v2, s[20:23], 0 idxen
buffer_store_dword v8, v0, s[24:27], 0 idxen
buffer_atomic_add v8, v9, s[28:31], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
