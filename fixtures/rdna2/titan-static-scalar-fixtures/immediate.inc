// SPDX-License-Identifier: GPL-3.0-or-later
s_not_b32 s12, -1
scalar s12, 0, 0
s_movk_i32 s12, -32768
scalar s12, 0xffff8000, 0
s_cmovk_i32 s12, 17
scalar s12, 0xffff8000, 0
// A false conditional move need not read or initialize its destination.
s_cmovk_i32 s19, 3
s_or_b32 s14, 1, 0
s_cmovk_i32 s19, -17
scalar s19, 0xffffffef, 1
s_cmovk_i32 s12, 23
scalar s12, 23, 1
s_mulk_i32 s12, -3
scalar s12, 0xffffffbb, 1
s_mov_b32 s12, 0x7fffffff
s_addk_i32 s12, 1
scalar s12, 0x80000000, 1
s_addk_i32 s12, 1
scalar s12, 0x80000001, 0
// Known scalar values directly feed the existing supported VOP2 SRC0 domain.
s_mov_b32 s15, 3
v_mov_b32_e32 v26, 11
v_subrev_nc_u32_e32 v27, s15, v26
expect v27, 8
v_mov_b32_e32 v28, s15
v_subrev_nc_u32_e32 v27, v28, v26
expect v27, 8
v_sub_nc_u32_e32 v27, s15, v26
expect v27, 0xfffffff8
v_lshlrev_b32_e32 v27, v28, v26
expect v27, 88
