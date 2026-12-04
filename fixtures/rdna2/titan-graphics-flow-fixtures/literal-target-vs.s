// SPDX-License-Identifier: GPL-3.0-or-later
.text
// s_branch +1 points inside the following literal instruction.
.long 0xbf820001
v_mov_b32_e32 v4, lit(0x12345678)
.include "vertex-tail.inc"
