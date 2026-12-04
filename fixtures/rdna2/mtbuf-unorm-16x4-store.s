// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, 0
buffer_load_dwordx4 v[4:7], v1, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
tbuffer_store_format_xyzw v[4:7], v0, s[4:7], 0 format:[BUF_FMT_16_16_16_16_UNORM] idxen
s_waitcnt_vscnt null, 0
s_endpgm
