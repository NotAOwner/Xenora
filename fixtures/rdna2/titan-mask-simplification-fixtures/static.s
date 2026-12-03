// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "setup.inc"
s_mov_b32 exec_lo, 0x80000001
.include "select.inc"
s_mov_b32 exec_lo, 0x7ffffffe
v_mov_b32_e32 v12, v5
s_mov_b32 exec_lo, -1
.include "store.inc"
