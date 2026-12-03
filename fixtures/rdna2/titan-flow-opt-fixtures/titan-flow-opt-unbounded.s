// SPDX-License-Identifier: GPL-3.0-or-later
// Deliberately unsupported data-dependent backward branch.
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 0
v_cmp_gt_u32_e32 vcc_lo, v1, v2
s_and_saveexec_b32 s12, vcc_lo
.Lback:
v_add_nc_u32_e32 v1, v1, v2
s_cbranch_execnz .Lback
s_mov_b32 exec_lo, s12
buffer_store_dword v1, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
