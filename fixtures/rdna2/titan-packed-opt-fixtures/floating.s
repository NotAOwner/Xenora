// SPDX-License-Identifier: GPL-3.0-or-later
.text
v_mov_b32_e32 v1, 0x3c003c00
v_mov_b32_e32 v2, 0x40004000
v_mov_b32_e32 v3, 0x3c003c00
v_pk_add_f16 v10, v1, v2
v_pk_add_f16 v20, v1, v2
v_pk_mul_f16 v11, v1, v2
v_pk_mul_f16 v21, v1, v2
v_pk_min_f16 v12, v1, v2
v_pk_min_f16 v22, v1, v2
v_pk_max_f16 v13, v1, v2
v_pk_max_f16 v23, v1, v2
v_pk_fma_f16 v14, v1, v2, v3
v_pk_fma_f16 v24, v1, v2, v3
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
