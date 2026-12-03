// SPDX-License-Identifier: GPL-3.0-or-later
.text
// This e64 form is outside the current decoder inventory.
v_mov_b32_e32 v1, lit(0x3f000001)
v_cvt_off_f32_i4_e64 v10, v1
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
