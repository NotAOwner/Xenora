// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Eight-word record: normal store [0,4), add at 4, compare-and-swap at 5.
v_mov_b32_e32 v8, 3
v_lshlrev_b32_e32 v1, v8, v0
v_mov_b32_e32 v8, 4
v_add_nc_u32_e64 v2, v1, v8
v_mov_b32_e32 v8, 5
v_add_nc_u32_e64 v3, v1, v8
// The load reads v4 as its index before overwriting the destination range.
v_mov_b32_e32 v4, v2
buffer_load_dwordx4 v[4:7], v4, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
buffer_atomic_add v4, v2, s[4:7], 0 idxen glc
s_waitcnt vmcnt(0)
buffer_atomic_cmpswap v[6:7], v3, s[4:7], 0 idxen glc
s_waitcnt vmcnt(0)
// Make both old-value witnesses observable even when the atomic was OOB.
v_mov_b32_e32 v8, 0x12345678
v_xor_b32_e32 v4, v8, v4
v_mov_b32_e32 v8, 0x87654321
v_xor_b32_e32 v6, v8, v6
buffer_store_dwordx4 v[4:7], v1, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
