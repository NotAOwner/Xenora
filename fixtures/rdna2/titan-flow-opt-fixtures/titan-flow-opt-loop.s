// SPDX-License-Identifier: GPL-3.0-or-later
// Original Wave32 control-flow witness: a statically bounded loop executes
// predicated integer writes, restores EXEC, then uses the preserved VCC for
// a whole-wave branch. Duplicate expressions remain observable in the output.
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 2
v_mov_b32_e32 v3, 3
v_mov_b32_e32 v4, 0
v_mov_b32_e32 v5, 0xfffffff0
v_mov_b32_e32 v6, 0
v_add_nc_u32_e32 v7, v2, v3
v_add_nc_u32_e32 v8, v2, v3
v_xor_b32_e32 v9, v1, v7
v_xor_b32_e32 v10, v1, v8
v_cmp_gt_u32_e32 vcc_lo, v1, v4
s_and_saveexec_b32 s12, vcc_lo
s_movk_i32 s20, 3
s_cmpk_lg_u32 s20, 0
s_cbranch_scc0 .Lafter_loop
.Lloop:
v_add_nc_u32_e32 v5, v5, v7
v_add_nc_u32_e32 v6, v6, v8
s_sub_u32 s20, s20, 1
s_cmpk_lg_u32 s20, 0
s_cbranch_scc0 .Lafter_loop
s_branch .Lloop
.Lafter_loop:
s_cbranch_execz .Lrestore
v_add_nc_u32_e64 v5, v5, v9
.Lrestore:
s_mov_b32 exec_lo, s12
s_cbranch_vccz .Ljoin
v_add_nc_u32_e64 v6, v6, v8
.Ljoin:
v_add_nc_u32_e32 v5, v5, v6
v_xor_b32_e32 v5, v5, v10
buffer_store_dword v5, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
