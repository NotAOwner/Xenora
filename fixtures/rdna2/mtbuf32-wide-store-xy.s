// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, 0
buffer_load_dwordx2 v[4:5], v1, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v8, 1
v_mov_b32_e32 v9, 31
v_lshlrev_b32_e32 v8, v9, v8
v_add_nc_u32_e64 v1, v0, v8
tbuffer_store_format_xy v[4:5], v1, s[4:7], 0 format:[BUF_FMT_32_32_UINT] idxen
s_waitcnt_vscnt null, 0
s_endpgm
