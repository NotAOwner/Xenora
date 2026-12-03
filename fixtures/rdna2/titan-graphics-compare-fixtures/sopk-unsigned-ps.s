// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_interp_p1_f32 v18, v0, attr0.x
v_interp_p2_f32 v18, v1, attr0.x
.include "checks.inc"
.include "sopk-unsigned.inc"
.include "finish.inc"
exp mrt0, v24, v25, v16, v25 done vm
s_endpgm
