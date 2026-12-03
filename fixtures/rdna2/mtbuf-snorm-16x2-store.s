// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, 0
buffer_load_dwordx2 v[4:5], v1, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
tbuffer_store_format_xy v[4:5], v0, s[4:7], 0 format:[BUF_FMT_16_16_SNORM] idxen
s_waitcnt_vscnt null, 0
s_endpgm
