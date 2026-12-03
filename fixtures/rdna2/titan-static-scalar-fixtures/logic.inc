// SPDX-License-Identifier: GPL-3.0-or-later
s_mov_b32 s13, 0x12345678
s_mov_b32 s14, 0x0f0f0f0f
s_and_b32 s12, s13, s14
scalar s12, 0x02040608, 1
s_or_b32 s12, s13, s14
scalar s12, 0x1f3f5f7f, 1
s_xor_b32 s12, s13, s13
scalar s12, 0, 0
s_andn2_b32 s12, s13, s14
scalar s12, 0x10305070, 1
s_orn2_b32 s12, s13, s14
scalar s12, 0xf2f4f6f8, 1
s_nand_b32 s12, s13, s14
scalar s12, 0xfdfbf9f7, 1
s_nor_b32 s12, s13, s14
scalar s12, 0xe0c0a080, 1
s_xnor_b32 s12, s13, s14
scalar s12, 0xe2c4a688, 1
s_lshl_b32 s12, 1, 33
scalar s12, 2, 1
s_lshr_b32 s12, 0x80000000, 32
scalar s12, 0x80000000, 1
s_ashr_i32 s12, s12, 31
scalar s12, 0xffffffff, 1
s_lshl_b32 s12, 0x80000000, 1
scalar s12, 0, 0
s_bfm_b32 s12, 31, 1
scalar s12, 0xfffffffe, 0
s_bfe_u32 s12, s13, 0x00080004
scalar s12, 0x67, 1
s_mov_b32 s15, 0x80
s_bfe_i32 s12, s15, 0x00080000
scalar s12, 0xffffff80, 1
s_bfe_u32 s12, s15, 0x00200004
scalar s12, 8, 1
s_bfe_i32 s12, s13, 0
scalar s12, 0, 0
