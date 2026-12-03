// SPDX-License-Identifier: GPL-3.0-or-later
// Original known-answer witness for AMD 70648 §§12.7, 12.12.
// v18 is supplied by each stage. All integer comparisons are exact dwords.
.macro expect reg, bits
  // Complement values the bounded move decoder would reject as an
  // unsupported inline float or a non-finite FP32 immediate.
  .if ((\bits & 0x7f800000) == 0x7f800000) || (\bits == 0x40000000) || (\bits == 0xc0000000)
    v_mov_b32_e32 v21, ((~\bits) & 0xffffffff)
    v_not_b32_e32 v21, v21
  .else
    v_mov_b32_e32 v21, \bits
  .endif
  v_xor_b32_e32 v22, \reg, v21
  v_or_b32_e32 v23, v23, v22
.endm

v_mov_b32_e32 v16, 0
v_not_b32_e32 v8, v16
v_mov_b32_e32 v9, 3
v_mov_b32_e32 v10, 0x80000000
v_mov_b32_e32 v11, 33
v_mov_b32_e32 v12, 0x34800000
v_mov_b32_e32 v13, 0x12ffffff
v_mov_b32_e32 v14, 0x3fffffff
v_not_b32_e32 v14, v14
v_mov_b32_e32 v15, 4
v_mov_b32_e32 v19, 0x0f0f0f0f
v_mov_b32_e32 v23, 0

v_add_nc_u32_e64 v20, v8, v9
expect v20, 0x00000002
v_sub_nc_u32_e64 v20, v9, v8
expect v20, 0x00000004
v_subrev_nc_u32_e64 v20, v9, v8
expect v20, 0xfffffffc

v_min_i32_e64 v20, v10, v9
expect v20, 0x80000000
v_max_i32_e64 v20, v10, v9
expect v20, 0x00000003
v_min_u32_e64 v20, v10, v9
expect v20, 0x00000003
v_max_u32_e64 v20, v10, v9
expect v20, 0x80000000

v_lshrrev_b32_e64 v20, v11, v10
expect v20, 0x40000000
v_ashrrev_i32_e64 v20, v11, v10
expect v20, 0xc0000000
v_lshlrev_b32_e64 v20, v11, v18
expect v20, 0x2468acf0

v_and_b32_e64 v20, v18, v19
expect v20, 0x02040608
v_or_b32_e64 v20, v18, v19
expect v20, 0x1f3f5f7f
v_xor_b32_e64 v20, v18, v19
expect v20, 0x1d3b5977
v_xnor_b32_e64 v20, v18, v19
expect v20, 0xe2c4a688

v_mul_i32_i24_e64 v20, v12, v9
expect v20, 0xfe800000
v_mul_hi_i32_i24_e64 v20, v12, v9
expect v20, 0xffffffff
v_mul_u32_u24_e64 v20, v13, v13
expect v20, 0xfe000001
v_mul_hi_u32_u24_e64 v20, v13, v13
expect v20, 0x0000ffff
// Bits 31:24 must be ignored, even when every low bit is zero or one.
v_mul_i32_i24_e64 v20, v10, v11
expect v20, 0x00000000
v_mul_hi_i32_i24_e64 v20, v10, v11
expect v20, 0x00000000
v_mul_u32_u24_e64 v20, v10, v11
expect v20, 0x00000000
v_mul_hi_u32_u24_e64 v20, v10, v11
expect v20, 0x00000000
v_mul_i32_i24_e64 v20, v8, v9
expect v20, 0xfffffffd
v_mul_hi_i32_i24_e64 v20, v8, v9
expect v20, 0xffffffff
v_mul_u32_u24_e64 v20, v8, v9
expect v20, 0x02fffffd
v_mul_hi_u32_u24_e64 v20, v8, v9
expect v20, 0x00000000

v_mul_lo_u32 v20, v14, v15
expect v20, 0x00000000
v_mul_hi_u32 v20, v14, v15
expect v20, 0x00000003
v_mul_hi_i32 v20, v14, v15
expect v20, 0xffffffff

// Shift counts are taken from only the low five bits.
v_mov_b32_e32 v17, 32
v_lshrrev_b32_e64 v20, v17, v10
expect v20, 0x80000000
v_ashrrev_i32_e64 v20, v17, v10
expect v20, 0x80000000
v_lshlrev_b32_e64 v20, v17, v18
expect v20, 0x12345678
v_lshrrev_b32_e64 v20, v8, v10
expect v20, 0x00000001
v_ashrrev_i32_e64 v20, v8, v10
expect v20, 0xffffffff
v_lshlrev_b32_e64 v20, v8, v9
expect v20, 0x80000000

// Destination aliases the first source, then the second source.
v_subrev_nc_u32_e64 v9, v9, v8
expect v9, 0xfffffffc
v_mul_hi_u32 v15, v14, v15
expect v15, 0x00000003

// An OR of differences is zero exactly when every expected dword matches.
v_cvt_f32_u32_e32 v24, v23
v_mov_b32_e32 v25, 1.0
