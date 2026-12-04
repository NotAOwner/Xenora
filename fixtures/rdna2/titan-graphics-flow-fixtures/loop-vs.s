// SPDX-License-Identifier: GPL-3.0-or-later
.text
// The crossed scalar shape is legal, but its sources are deliberately
// uninitialized. They are never read along the executed path.
s_branch input_begin
s_add_u32 s17, s18, s19
input_begin:
v_mov_b32_e32 v18, v4
.include "flow.inc"
exp pos0, v0, v1, v2, v3 done
exp param0, v24, v25, v26, v25
s_endpgm
