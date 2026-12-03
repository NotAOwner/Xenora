// SPDX-License-Identifier: GPL-3.0-or-later
// Identical dwords, compared as unsigned magnitudes.
s_mov_b32 s12, -1
s_mov_b32 s13, 1
s_cmp_eq_u32 s12, s12
flag 1
s_cmp_eq_u32 s12, s13
flag 0
s_cmp_lg_u32 s12, s12
flag 0
s_cmp_lg_u32 s12, s13
flag 1
s_cmp_gt_u32 s12, s13
flag 1
s_cmp_gt_u32 s13, s12
flag 0
s_cmp_ge_u32 s12, s12
flag 1
s_cmp_ge_u32 s13, s12
flag 0
s_cmp_lt_u32 s13, s12
flag 1
s_cmp_lt_u32 s12, s13
flag 0
s_cmp_le_u32 s13, s12
flag 1
s_cmp_le_u32 s12, s13
flag 0
s_cmp_eq_u32 1, 1
flag 1
s_cmp_lg_u32 s13, 0x80000000
flag 1
s_cmp_eq_u32 0x80000000, s13
flag 0
// This false/true compare chain controls the preexisting conditional move.
s_mov_b32 s16, 11
s_cmovk_i32 s16, 22
scalar s16, 11
s_cmp_eq_u32 s13, 1
s_cmovk_i32 s16, 22
scalar s16, 22
scalar s12, 0xffffffff
scalar s13, 1
