// SPDX-License-Identifier: GPL-3.0-or-later
.text
s_mov_b32 s12, lit(0x80000001)
v_trunc_f32_e32 v10, lit(0xbf000001)
v_floor_f32_e32 v11, s12
v_ceil_f32_e32 v12, lit(0x00000001)
v_rndne_f32_e32 v13, lit(0x3fc00000)
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
