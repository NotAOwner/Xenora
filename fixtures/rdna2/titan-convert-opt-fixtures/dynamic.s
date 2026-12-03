// SPDX-License-Identifier: GPL-3.0-or-later
.text
// Preserve the input in v1, test aliasing and repeated expression keys.
buffer_load_dword v1, v0, s[0:3], 0 idxen
s_waitcnt vmcnt(0)
v_cvt_f32_i32_e32 v10, v1
v_cvt_f32_i32_e64 v30, v1
v_cvt_f32_u32_e32 v11, v1
v_cvt_f32_u32_e64 v31, v1
v_cvt_f32_ubyte0_e32 v12, v1
v_cvt_f32_ubyte0_e64 v32, v1
v_cvt_f32_ubyte1_e32 v13, v1
v_cvt_f32_ubyte1_e64 v33, v1
v_cvt_f32_ubyte2_e32 v14, v1
v_cvt_f32_ubyte2_e64 v34, v1
v_cvt_f32_ubyte3_e32 v15, v1
v_cvt_f32_ubyte3_e64 v35, v1
v_cvt_off_f32_i4_e32 v16, v1
v_cvt_u32_f32_e32 v17, v1
v_cvt_i32_f32_e32 v18, v1
v_cvt_rpi_i32_f32_e32 v19, v1
v_cvt_rpi_i32_f32_e64 v39, v1
v_cvt_flr_i32_f32_e32 v20, v1
v_cvt_flr_i32_f32_e64 v40, v1
v_mov_b32_e32 v2, v1
v_cvt_f32_u32_e32 v2, v2
v_cvt_i32_f32_e32 v2, v2
buffer_store_dword v10, v0, s[4:7], 0 idxen
s_waitcnt_vscnt null, 0
s_endpgm
