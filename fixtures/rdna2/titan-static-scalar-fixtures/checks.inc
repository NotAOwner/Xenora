// SPDX-License-Identifier: GPL-3.0-or-later
// Compare exact dwords, constructing nonfinite bit patterns through complement.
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
.macro scalar reg, value, flag
  v_mov_b32_e32 v20, \reg
  expect v20, \value
  s_cselect_b32 s104, 1, 0
  v_mov_b32_e32 v20, s104
  expect v20, \flag
.endm
v_mov_b32_e32 v23, 0
