// SPDX-License-Identifier: GPL-3.0-or-later
// Full-width carry and products; SCC preservation on multiplication.
s_mov_b32 s13, 0x80000000
s_absdiff_i32 s12, s13, 1
scalar s12, 0x7fffffff, 1
s_lshl1_add_u32 s12, s13, 3
scalar s12, 3, 1
s_lshl2_add_u32 s12, 3, 5
scalar s12, 17, 0
s_lshl3_add_u32 s12, 0x20000000, 9
scalar s12, 9, 1
s_lshl4_add_u32 s12, 1, 2
scalar s12, 18, 0
s_mul_i32 s12, -3, 7
scalar s12, 0xffffffeb, 0
s_or_b32 s15, 1, 0
s_mul_hi_u32 s12, -1, -1
scalar s12, 0xfffffffe, 1
s_mul_hi_i32 s12, s13, 3
scalar s12, 0xfffffffe, 1
