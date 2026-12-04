// SPDX-License-Identifier: GPL-3.0-or-later
.text
// The crossed scalar shape is legal, but its sources are deliberately
// uninitialized. They are never read along the executed path.
s_branch input_begin
s_add_u32 s17, s18, s19
input_begin:
v_interp_p1_f32 v18, v0, attr0.x
v_interp_p2_f32 v18, v1, attr0.x
.include "flow.inc"
exp mrt0, v24, v25, v26, v25 done vm
s_endpgm
