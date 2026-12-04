// SPDX-License-Identifier: GPL-3.0-or-later
// Independent low and high halves, including the last valid pair.
s_mov_b32 s12, 0x89abcdef
s_mov_b32 s13, 0x01234567
s_mov_b32 s104, s12
s_mov_b32 s105, s13
s_cmp_eq_u64 s[12:13], s[104:105]
flag 1
s_cmp_lg_u64 s[12:13], s[104:105]
flag 0
s_mov_b32 s105, 0x01234568
s_cmp_eq_u64 s[12:13], s[104:105]
flag 0
s_cmp_lg_u64 s[12:13], s[104:105]
flag 1
s_mov_b32 s105, s13
s_mov_b32 s104, 0x89abcdee
s_cmp_eq_u64 s[12:13], s[104:105]
flag 0
s_cmp_lg_u64 s[104:105], s[12:13]
flag 1
s_cmp_eq_u64 s[12:13], s[12:13]
flag 1
scalar s12, 0x89abcdef
scalar s13, 0x01234567
scalar s104, 0x89abcdee
scalar s105, 0x01234567

// B32 indexes use 5 bits; B64 indexes use 6.
s_mov_b32 s12, 0x80000001
s_mov_b32 s16, 32
s_bitcmp1_b32 s12, s16
flag 1
s_bitcmp0_b32 s12, s16
flag 0
s_mov_b32 s16, -2
s_bitcmp1_b32 s12, s16
flag 0
s_bitcmp0_b32 s12, s16
flag 1
s_mov_b32 s16, -1
s_bitcmp1_b32 s12, s16
flag 1

s_mov_b32 s12, 1
s_mov_b32 s13, 0x80000002
s_mov_b32 s16, 33
s_bitcmp1_b64 s[12:13], s16
flag 1
s_bitcmp0_b64 s[12:13], s16
flag 0
s_mov_b32 s16, 32
s_bitcmp1_b64 s[12:13], s16
flag 0
s_bitcmp0_b64 s[12:13], s16
flag 1
s_mov_b32 s16, -1
s_bitcmp1_b64 s[12:13], s16
flag 1
s_mov_b32 s16, 64
s_bitcmp1_b64 s[12:13], s16
flag 1
scalar s12, 1
scalar s13, 0x80000002
scalar s16, 64
