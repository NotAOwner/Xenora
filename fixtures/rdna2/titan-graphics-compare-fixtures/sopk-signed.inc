// SPDX-License-Identifier: GPL-3.0-or-later
// Sign-extend SIMM16 0xffff to -1.
s_mov_b32 s12, -1
s_mov_b32 s13, 0x0000ffff
s_mov_b32 s14, 0x80000000
s_cmpk_eq_i32 s12, -1
flag 1
s_cmpk_eq_i32 s13, -1
flag 0
s_cmpk_lg_i32 s13, -1
flag 1
s_cmpk_lg_i32 s12, -1
flag 0
s_cmpk_gt_i32 s13, -1
flag 1
s_cmpk_gt_i32 s12, -1
flag 0
s_cmpk_ge_i32 s12, -1
flag 1
s_cmpk_ge_i32 s14, -1
flag 0
s_cmpk_lt_i32 s14, -1
flag 1
s_cmpk_lt_i32 s12, -1
flag 0
s_cmpk_le_i32 s12, -1
flag 1
s_cmpk_le_i32 s13, -1
flag 0
s_mov_b32 s15, 0xffff8000
s_cmpk_eq_i32 s15, -32768
flag 1
s_mov_b32 s15, 0x00008000
s_cmpk_gt_i32 s15, -32768
flag 1
scalar s12, 0xffffffff
scalar s13, 0x0000ffff
scalar s14, 0x80000000
scalar s15, 0x00008000
