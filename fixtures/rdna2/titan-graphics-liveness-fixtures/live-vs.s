// SPDX-License-Identifier: GPL-3.0-or-later
.text
// The first constant and its transitive XOR/OR users are dead.
v_mov_b32_e32 v8, 1
v_xor_b32_e32 v9, v8, v4
v_or_b32_e32 v10, v9, v5
// The new v8 reaches the output via multiplication.
v_mov_b32_e32 v8, lit(0x3f000000)
v_mul_f32_e32 v11, v8, v4
// An aliased overwrite is dead, but the restored original value is live.
v_mov_b32_e32 v12, v5
v_xor_b32_e32 v12, v12, v6
v_mov_b32_e32 v12, v5
exp pos0, v0, v1, v2, v3 done
exp param0, v11, v12, v6, v7
s_endpgm
