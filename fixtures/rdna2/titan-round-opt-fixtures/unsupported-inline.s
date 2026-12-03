// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_trunc_f32_e32 v10, 1
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
