// SPDX-License-Identifier: GPL-3.0-or-later
// Original disjoint LDS accumulation workload. The test substitutes one
// literal addend and checks every final word against a known answer.
.text
v_mov_b32_e32 v2, v0
buffer_load_dword v5, v2, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v1, 2
v_lshlrev_b32_e32 v2, v1, v2
v_mov_b32_e32 v3, 0x7c
v_and_b32_e32 v2, v3, v2
ds_write_b32 v2, v5 offset:128
s_waitcnt lgkmcnt(0)
s_barrier
v_mov_b32_e32 v9, 0x12345678
.rept 48
    ds_add_f32 v2, v9 offset:128
    s_waitcnt lgkmcnt(0)
.endr
ds_read_b32 v8, v2 offset:128
s_waitcnt lgkmcnt(0)
buffer_store_dword v8, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
