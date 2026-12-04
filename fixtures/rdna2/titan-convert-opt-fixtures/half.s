// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Half conversions remain in the baseline numerical path.
v_mov_b32_e32 v1, 0x00003c00
v_cvt_f32_f16_e32 v10, v1
v_mov_b32_e32 v2, 0x3f800000
v_cvt_f16_f32_e32 v11, v2
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
