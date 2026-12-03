// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Reuse the independently derived original 24 exact literal witnesses from
// the earlier graphics batch. This program's dynamic-input operand is constant.
v_mov_b32_e32 v18, lit(0x3e800000)
.include "../titan-graphics-ternary-fixtures/ternary-checks.inc"
buffer_store_dword v23, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
