// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_branch join
s_mov_b32 exec_lo, -1
join:
.include "vertex-tail.inc"
