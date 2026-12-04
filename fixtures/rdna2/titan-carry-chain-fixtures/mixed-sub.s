// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Four-word record: low limb, high limb, active selector, unused input.
v_mov_b32_e32 v2, 2
v_lshlrev_b32_e32 v1, v2, v0
buffer_load_dwordx4 v[4:7], v1, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v8, 0x80000001
v_mov_b32_e32 v9, -2
v_cmp_ne_u32_e32 vcc_lo, 0, v6
v_mov_b32_e32 v6, 0x12345678
s_and_saveexec_b32 s10, vcc_lo
s_mov_b32 vcc_lo, 0
// Subtract 0xfffffffe80000001, feeding the e64 low borrow into the e32 reverse subtract.
v_sub_co_ci_u32_e64 v4, vcc_lo, v4, v8, vcc_lo
v_mov_b32_e32 v6, vcc_lo
v_subrev_co_ci_u32_e32 v5, vcc_lo, v9, v5, vcc_lo
// Inactive data and intermediate-mask destination retain their old values.
// Restore EXEC before capturing the final mask for every present lane.
s_mov_b32 exec_lo, s10
v_mov_b32_e32 v7, vcc_lo
buffer_store_dwordx4 v[4:7], v1, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
