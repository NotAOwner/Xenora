// SPDX-License-Identifier: GPL-3.0-or-later
// Each wave owns 32 separate words at byte offsets 192 through 316.
// The XOR mask is patched with exact operand-domain witnesses by the tests.
v_mov_b32_e32 v2, v0
buffer_load_dword v5, v2, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v3, 2
v_lshlrev_b32_e32 v2, v3, v2
v_mov_b32_e32 v3, 0x7c
v_and_b32_e32 v2, v2, v3
v_mov_b32_e32 v7, lit(0x12345678)
v_xor_b32_e32 v6, v5, v7
