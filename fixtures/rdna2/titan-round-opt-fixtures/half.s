// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, lit(0x00003e00)
v_trunc_f16_e32 v10, v1
v_floor_f16_e32 v11, v1
v_ceil_f16_e32 v12, v1
v_rndne_f16_e32 v13, v1
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
