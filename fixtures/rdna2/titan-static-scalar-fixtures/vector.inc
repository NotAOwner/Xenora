// SPDX-License-Identifier: GPL-3.0-or-later
// All 12 integer VOP2 forms whose existing decoder admits a scalar SRC0.
s_mov_b32 s15, 0x80fffffe
bits v26, 0x00ffffff
v_mul_i32_i24_e32 v27, s15, v26
expect v27, 2
v_mul_hi_i32_i24_e32 v27, s15, v26
expect v27, 0
v_mul_u32_u24_e32 v27, s15, v26
expect v27, 0xfd000002
v_mul_hi_u32_u24_e32 v27, s15, v26
expect v27, 0xffff
v_min_i32_e32 v27, s15, v26
expect v27, 0x80fffffe
v_max_i32_e32 v27, s15, v26
expect v27, 0x00ffffff
v_min_u32_e32 v27, s15, v26
expect v27, 0x00ffffff
v_max_u32_e32 v27, s15, v26
expect v27, 0x80fffffe
v_xnor_b32_e32 v27, s15, v26
expect v27, 0x7ffffffe
v_add_nc_u32_e32 v27, s15, v26
expect v27, 0x81fffffd
v_sub_nc_u32_e32 v27, s15, v26
expect v27, 0x7fffffff
v_subrev_nc_u32_e32 v27, s15, v26
expect v27, 0x80000001
// The SGPR MOV snapshots the bits before the scalar register is overwritten.
s_mov_b32 s15, 0xffffffff
v_mov_b32_e32 v28, s15
s_mov_b32 s15, 3
expect v28, 0xffffffff
v_mov_b32_e32 v28, s15
bits v26, 0x80000001
v_lshrrev_b32_e32 v27, v28, v26
expect v27, 0x10000000
v_ashrrev_i32_e32 v27, v28, v26
expect v27, 0xf0000000
