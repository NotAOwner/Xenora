// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_branch join
s_mov_b32 s12, 9
join:
v_mov_b32_e32 v4, s12
.include "vertex-tail.inc"
