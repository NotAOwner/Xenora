// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v18, v4
.include "checks.inc"
.include "sopk-unsigned.inc"
.include "finish.inc"
exp pos0, v0, v1, v2, v3 done
exp param0, v24, v25, v16, v25
s_endpgm
