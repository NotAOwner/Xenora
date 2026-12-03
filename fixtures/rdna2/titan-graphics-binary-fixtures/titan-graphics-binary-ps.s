// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v18, 0x12345678
.include "titan-graphics-binary-checks.inc"
exp mrt0, v24, v25, v16, v25 done vm
s_endpgm
