// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Fixed values spanning signed and unsigned half boundaries.
v_mov_b32_e32 v1, 0x80007fff
v_mov_b32_e32 v2, 0xffff0002
v_mov_b32_e32 v3, 0x0001fffe
v_mov_b32_e32 v4, 0x80ff7f01
v_mov_b32_e32 v5, 0x02ff80fe
v_mov_b32_e32 v6, 0xfffffffe
v_mov_b32_e32 v7, 0x0001ffff
v_mov_b32_e32 v8, 0x001f0010
v_mov_b32_e32 v9, 0x8001ffff

// Every integer packed form, default selection.
v_pk_mul_lo_u16 v10, v1, v2
v_pk_add_i16 v11, v1, v2
v_pk_sub_i16 v12, v1, v2
v_pk_lshlrev_b16 v13, v1, v2
v_pk_lshrrev_b16 v14, v1, v2
v_pk_ashrrev_i16 v15, v1, v2
v_pk_max_i16 v16, v1, v2
v_pk_min_i16 v17, v1, v2
v_pk_mad_i16 v18, v1, v2, v3
v_pk_mad_u16 v19, v1, v2, v3
v_pk_add_u16 v20, v1, v2
v_pk_sub_u16 v21, v1, v2
v_pk_max_u16 v22, v1, v2
v_pk_min_u16 v23, v1, v2
v_dot2_i32_i16 v24, v1, v2, v3
v_dot2_u32_u16 v25, v1, v2, v3
v_dot4_i32_i8 v26, v1, v2, v3
v_dot4_u32_u8 v27, v1, v2, v3
v_dot8_i32_i4 v28, v1, v2, v3
v_dot8_u32_u4 v29, v1, v2, v3

// Independently select source halves for all fourteen per-half forms.
v_pk_mul_lo_u16 v30, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_add_i16 v31, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_sub_i16 v32, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_lshlrev_b16 v33, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_lshrrev_b16 v34, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_ashrrev_i16 v35, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_max_i16 v36, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_min_i16 v37, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_mad_i16 v38, v1, v2, v3 op_sel:[1,0,1] op_sel_hi:[0,1,0]
v_pk_mad_u16 v39, v1, v2, v3 op_sel:[1,0,1] op_sel_hi:[0,1,0]
v_pk_add_u16 v40, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_sub_u16 v41, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_max_u16 v42, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]
v_pk_min_u16 v43, v1, v2 op_sel:[1,0] op_sel_hi:[0,1]

// Every integer clamp-capable operation.
v_pk_add_i16 v44, v1, v2 clamp
v_pk_sub_i16 v45, v1, v2 clamp
v_pk_mad_i16 v46, v1, v2, v3 clamp
v_pk_mad_u16 v47, v1, v2, v3 clamp
v_pk_add_u16 v48, v1, v2 clamp
v_pk_sub_u16 v49, v1, v2 clamp
v_pk_mad_i16 v50, v1, v2, v3 op_sel:[1,0,1] op_sel_hi:[0,1,0] clamp
v_pk_mad_u16 v51, v1, v2, v3 op_sel:[1,0,1] op_sel_hi:[0,1,0] clamp
v_pk_sub_i16 v52, v1, v7
v_pk_sub_i16 v53, v1, v7 clamp
v_pk_lshlrev_b16 v54, v8, v9
v_pk_lshrrev_b16 v55, v8, v9
v_pk_ashrrev_i16 v56, v8, v9

// Additional mixed-lane dot witnesses with a full 32-bit accumulator.
v_dot2_i32_i16 v60, v4, v5, v6
v_dot2_u32_u16 v61, v4, v5, v6
v_dot4_i32_i8 v62, v4, v5, v6
v_dot4_u32_u8 v63, v4, v5, v6
v_dot8_i32_i4 v64, v4, v5, v6
v_dot8_u32_u4 v65, v4, v5, v6
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
