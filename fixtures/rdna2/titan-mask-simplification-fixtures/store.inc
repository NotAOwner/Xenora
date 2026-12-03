// SPDX-License-Identifier: GPL-3.0-or-later
// Tests select each observable VGPR independently at this store.
buffer_store_dword v4, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
