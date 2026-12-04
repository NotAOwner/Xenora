// SPDX-License-Identifier: GPL-3.0-or-later
// -1 compared to +1. The first compare must initialize SCC by itself.
s_mov_b32 s12, -1
s_mov_b32 s13, 1
s_cmp_eq_i32 s12, s13
flag 0
s_cmp_eq_i32 s12, s12
flag 1
s_cmp_lg_i32 s12, s13
flag 1
s_cmp_lg_i32 s13, s13
flag 0
s_cmp_gt_i32 s12, s13
flag 0
s_cmp_gt_i32 s13, s12
flag 1
s_cmp_ge_i32 s12, s13
flag 0
s_cmp_ge_i32 s13, s13
flag 1
s_cmp_lt_i32 s12, s13
flag 1
s_cmp_lt_i32 s13, s12
flag 0
s_cmp_le_i32 s12, s12
flag 1
s_cmp_le_i32 s13, s12
flag 0
s_cmp_lt_i32 s12, 0x7fffffff
flag 1
s_cmp_gt_i32 0x7fffffff, s12
flag 1
scalar s12, 0xffffffff
scalar s13, 1
