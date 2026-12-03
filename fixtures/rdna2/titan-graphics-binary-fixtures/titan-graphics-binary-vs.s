// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Use the actual vertex color's x component as one raw integer operand.
v_mov_b32_e32 v18, v4
.include "titan-graphics-binary-checks.inc"
exp pos0, v0, v1, v2, v3 done
exp param0, v24, v25, v16, v25
s_endpgm
