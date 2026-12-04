// SPDX-License-Identifier: GPL-3.0-or-later
.text
spin:
v_mov_b32_e32 v4, v4
s_branch spin
.include "vertex-tail.inc"
