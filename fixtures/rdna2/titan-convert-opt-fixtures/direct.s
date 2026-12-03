// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Direct E32 sources, including known SGPRs, literals and integer inline constants.
s_mov_b32 s12, lit(0x80000081)
s_mov_b32 s13, lit(0x80000001)
v_cvt_f32_u32_e32 v10, lit(0x01000001)
v_cvt_f32_i32_e32 v11, -16
v_cvt_f32_u32_e32 v12, s12
v_cvt_u32_f32_e32 v13, lit(0x4f800000)
v_cvt_flr_i32_f32_e32 v14, s13
v_cvt_rpi_i32_f32_e32 v15, lit(0x3effffff)
v_cvt_off_f32_i4_e32 v16, -8
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
