// SPDX-License-Identifier: GPL-3.0-or-later
// Start with false SCC, then check both changes and preservation.
s_not_b32 s12, -1
scalar s12, 0, 0
s_mov_b32 s105, 0x89abcdef
scalar s105, 0x89abcdef, 0
s_brev_b32 s12, s105
scalar s12, 0xf7b3d591, 0
s_bcnt0_i32_b32 s12, -1
scalar s12, 0, 0
s_bcnt1_i32_b32 s12, 0x80000001
scalar s12, 2, 1
s_ff0_i32_b32 s12, -1
scalar s12, 0xffffffff, 1
s_ff0_i32_b32 s12, 7
scalar s12, 3, 1
s_ff1_i32_b32 s12, 0
scalar s12, 0xffffffff, 1
s_ff1_i32_b32 s12, 0x80000000
scalar s12, 31, 1
s_flbit_i32_b32 s12, 8
scalar s12, 28, 1
s_flbit_i32 s12, -2
scalar s12, 31, 1
s_sext_i32_i8 s12, 0x12345680
scalar s12, 0xffffff80, 1
s_sext_i32_i16 s12, 0x12348001
scalar s12, 0xffff8001, 1
s_abs_i32 s12, 0x80000000
scalar s12, 0x80000000, 1
s_abs_i32 s12, 0
scalar s12, 0, 0
