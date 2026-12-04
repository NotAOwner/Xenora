// SPDX-License-Identifier: GPL-3.0-or-later
.text
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_mov_b32_e32 v2, 0xffff0002
v_mov_b32_e32 v3, 0x0001fffe
v_mov_b32_e32 v4, 0xffff0002
v_pk_mul_lo_u16 v10, v1, v2
v_pk_mul_lo_u16 v40, v1, v2
v_pk_add_i16 v11, v1, v2
v_pk_add_i16 v41, v1, v2
v_pk_sub_i16 v12, v1, v2
v_pk_sub_i16 v42, v1, v2
v_pk_lshlrev_b16 v13, v1, v2
v_pk_lshlrev_b16 v43, v1, v2
v_pk_lshrrev_b16 v14, v1, v2
v_pk_lshrrev_b16 v44, v1, v2
v_pk_ashrrev_i16 v15, v1, v2
v_pk_ashrrev_i16 v45, v1, v2
v_pk_max_i16 v16, v1, v2
v_pk_max_i16 v46, v1, v2
v_pk_min_i16 v17, v1, v2
v_pk_min_i16 v47, v1, v2
v_pk_mad_i16 v18, v1, v2, v3
v_pk_mad_i16 v48, v1, v2, v3
v_pk_mad_u16 v19, v1, v2, v3
v_pk_mad_u16 v49, v1, v2, v3
v_pk_add_u16 v20, v1, v2
v_pk_add_u16 v50, v1, v2
v_pk_sub_u16 v21, v1, v2
v_pk_sub_u16 v51, v1, v2
v_pk_max_u16 v22, v1, v2
v_pk_max_u16 v52, v1, v2
v_pk_min_u16 v23, v1, v2
v_pk_min_u16 v53, v1, v2
v_dot2_i32_i16 v24, v1, v2, v3
v_dot2_i32_i16 v54, v1, v2, v3
v_dot2_u32_u16 v25, v1, v2, v3
v_dot2_u32_u16 v55, v1, v2, v3
v_dot4_i32_i8 v26, v1, v2, v3
v_dot4_i32_i8 v56, v1, v2, v3
v_dot4_u32_u8 v27, v1, v2, v3
v_dot4_u32_u8 v57, v1, v2, v3
v_dot8_i32_i4 v28, v1, v2, v3
v_dot8_i32_i4 v58, v1, v2, v3
v_dot8_u32_u4 v29, v1, v2, v3
v_dot8_u32_u4 v59, v1, v2, v3

// Identical constant bits, but independently defined; then distinct keys.
v_pk_add_i16 v70, v1, v4
v_pk_add_i16 v71, v1, v2 op_sel:[1,0]
v_pk_add_i16 v72, v1, v2 op_sel_hi:[0,1]
v_pk_add_i16 v73, v1, v2 clamp
v_pk_sub_i16 v74, v2, v1
v_pk_mad_i16 v75, v1, v2, v4
v_dot2_i32_i16 v76, v1, v2, v4
v_pk_add_i16 v77, v1, v2 op_sel:[1,0]
v_pk_add_i16 v78, v1, v2 op_sel:[1,0] op_sel_hi:[0,1] clamp
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
