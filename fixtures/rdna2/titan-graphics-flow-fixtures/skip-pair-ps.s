// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_branch join
v_interp_p1_f32 v8, v0, attr0.x
v_interp_p2_f32 v8, v1, attr0.x
join:
.include "pixel-tail.inc"
