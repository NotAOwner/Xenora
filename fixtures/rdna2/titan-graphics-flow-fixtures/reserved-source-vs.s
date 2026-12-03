// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_branch join
s_cmp_eq_u32 s12, s0
join:
.include "vertex-tail.inc"
