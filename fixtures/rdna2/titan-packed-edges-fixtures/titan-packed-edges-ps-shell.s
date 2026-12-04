// SPDX-License-Identifier: GPL-3.0-or-later
// Test template: replace all four literal words and the VOP3P instruction.
.text
v_mov_b32_e32 v4, 0x12345678
v_mov_b32_e32 v5, 0x12345678
v_mov_b32_e32 v6, 0x12345678
v_mov_b32_e32 v7, 0x12345678
v_pk_add_f16 v4, v4, v5
v_mov_b32_e32 v4, v4
v_xor_b32_e32 v8, v4, v7
v_cvt_f32_u32_e32 v8, v8
v_mov_b32_e32 v9, 1.0
v_mov_b32_e32 v10, 0
exp mrt0, v8, v9, v10, v9 done vm
s_endpgm
