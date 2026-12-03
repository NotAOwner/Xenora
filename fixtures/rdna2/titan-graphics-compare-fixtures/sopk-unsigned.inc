// SPDX-License-Identifier: GPL-3.0-or-later
// Zero-extend the same SIMM16 bits to 65535.
s_mov_b32 s12, -1
s_mov_b32 s13, 0x0000ffff
s_mov_b32 s14, 0
s_cmpk_eq_u32 s13, 0xffff
flag 1
s_cmpk_eq_u32 s12, 0xffff
flag 0
s_cmpk_lg_u32 s12, 0xffff
flag 1
s_cmpk_lg_u32 s13, 0xffff
flag 0
s_cmpk_gt_u32 s12, 0xffff
flag 1
s_cmpk_gt_u32 s13, 0xffff
flag 0
s_cmpk_ge_u32 s13, 0xffff
flag 1
s_cmpk_ge_u32 s14, 0xffff
flag 0
s_cmpk_lt_u32 s14, 0xffff
flag 1
s_cmpk_lt_u32 s13, 0xffff
flag 0
s_cmpk_le_u32 s13, 0xffff
flag 1
s_cmpk_le_u32 s12, 0xffff
flag 0
s_mov_b32 s15, 0xffff8000
s_cmpk_eq_u32 s15, 0x8000
flag 0
s_mov_b32 s15, 0x00008000
s_cmpk_eq_u32 s15, 0x8000
flag 1
s_cmpk_lt_u32 s14, 0x00ff
flag 1
scalar s12, 0xffffffff
scalar s13, 0x0000ffff
scalar s14, 0
scalar s15, 0x00008000
