// SPDX-License-Identifier: GPL-3.0-or-later
// Exact dword witnesses for the public RDNA 2 three-VGPR default-field forms.
// v18 holds one actual vertex input or interpolated pixel input.
.macro bits reg, value
  .if ((\value & 0x7f800000) == 0x7f800000)
    v_mov_b32_e32 \reg, lit((~\value) & 0xffffffff)
    v_not_b32_e32 \reg, \reg
  .else
    v_mov_b32_e32 \reg, lit(\value)
  .endif
.endm
.macro expect reg, value
  bits v21, \value
  v_xor_b32_e32 v22, \reg, v21
  v_or_b32_e32 v23, v23, v22
.endm

bits v8, 0x80000000
v_not_b32_e32 v9, v8
bits v10, 0x12345678
bits v11, 0x89abcdef
v_mov_b32_e32 v12, 1
v_mov_b32_e32 v13, 31
v_mov_b32_e32 v14, 32
v_mov_b32_e32 v15, 33
v_mov_b32_e32 v16, 0
v_mov_b32_e32 v17, 4
bits v19, 0x0f0f0f0f
v_mov_b32_e32 v20, 8
v_mov_b32_e32 v26, 7
v_mov_b32_e32 v23, 0

// Bitfield width and offset use five bits; signed extraction sign extends.
v_bfe_u32 v24, v11, v17, v17
expect v24, 0x0000000e
v_bfe_i32 v24, v11, v15, v13
expect v24, 0xc4d5e6f7
v_bfe_i32 v24, v11, v13, v14
expect v24, 0x00000000
v_bfe_u32 v24, v11, v14, v15
expect v24, 0x00000001
v_bfe_i32 v24, v8, v13, v17
expect v24, 0xffffffff
v_bfi_b32 v24, v19, v10, v11
expect v24, 0x82a4c6e8

// The first source is the high word of the concatenation.
v_alignbit_b32 v24, v10, v11, v13
expect v24, 0x2468acf1
v_alignbit_b32 v24, v10, v11, v14
expect v24, 0x89abcdef
v_alignbyte_b32 v24, v10, v11, v17
expect v24, 0x12345678
v_alignbyte_b32 v24, v10, v11, v26
expect v24, 0x00000012
v_alignbyte_b32 v24, v10, v11, v20
expect v24, 0x00000000
v_alignbyte_b32 v24, v10, v11, v15
expect v24, 0x7889abcd

v_min3_i32 v24, v8, v9, v10
expect v24, 0x80000000
v_max3_i32 v24, v8, v9, v10
expect v24, 0x7fffffff
v_med3_i32 v24, v8, v9, v10
expect v24, 0x12345678
v_min3_u32 v24, v8, v9, v10
expect v24, 0x12345678
v_max3_u32 v24, v8, v9, v10
expect v24, 0x80000000
v_med3_u32 v24, v8, v9, v10
expect v24, 0x7fffffff

// Alias the destination with each of the three source positions.
v_mov_b32_e32 v25, v10
v_add3_u32 v25, v25, v11, v9
expect v25, 0x1be02466
v_mov_b32_e32 v25, v15
v_lshl_add_u32 v25, v10, v25, v11
expect v25, 0xae147adf
v_mov_b32_e32 v25, v15
v_add_lshl_u32 v25, v10, v11, v25
expect v25, 0x37c048ce

// The actual floating input is 0.25 (raw dword 0x3e800000).
// Changing it to 0.5 must produce a visible nonzero failure witness.
v_lshl_or_b32 v24, v18, v15, v10
expect v24, 0x7f345678
v_and_or_b32 v24, v10, v19, v11
expect v24, 0x8bafcfef
v_or3_b32 v24, v10, v11, v19
expect v24, 0x9fbfdfff

v_cvt_f32_u32_e32 v24, v23
v_mov_b32_e32 v25, 0x3f800000
