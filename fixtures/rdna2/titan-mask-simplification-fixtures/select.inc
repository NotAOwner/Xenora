// SPDX-License-Identifier: GPL-3.0-or-later
// Identical dynamic computation and identical exact constant.
v_xor_b32_e32 v4, v1, v2
v_mov_b32_e32 v6, 0x7fc00001
// Distinct NaN dwords remain distinct, as do signed zeros.
v_mov_b32_e32 v7, 0x7fc00002
// Two same ordered choices under the same mask.
v_mov_b32_e32 v8, v5
v_mov_b32_e32 v9, v5
// Opposite choices must not reuse the previous merge.
v_mov_b32_e32 v11, v4
v_mov_b32_e32 v14, 0x80000000
// Same destination and source are the same SSA value.
v_mov_b32_e32 v15, v15
