// SPDX-License-Identifier: GPL-3.0-or-later
// Loads four color dwords from the synthetic b0 constant-buffer descriptor
// s[28:31], waits for the scalar load, and exports them as mrt0.
.text
s_buffer_load_dwordx4 s[44:47], s[28:31], 0x00
s_waitcnt lgkmcnt(0)
v_mov_b32_e32 v2, s44
v_mov_b32_e32 v3, s45
v_mov_b32_e32 v4, s46
v_mov_b32_e32 v5, s47
exp mrt0, v2, v3, v4, v5 done vm
s_endpgm
