// SPDX-License-Identifier: GPL-3.0-or-later
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
tbuffer_load_format_xyzw v[4:7], v1, s[0:3], 0 format:[BUF_FMT_16_16_16_16_SNORM] idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v8, 2
v_lshlrev_b32_e32 v1, v8, v0
buffer_store_dwordx4 v[4:7], v1, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
