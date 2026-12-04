// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_branch join
s_cmp_eq_u64 s[10:11], s[12:13]
join:
.include "vertex-tail.inc"
