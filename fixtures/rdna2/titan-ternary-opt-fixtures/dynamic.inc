// SPDX-License-Identifier: GPL-3.0-or-later
// A four-word shared record [a,b,c,d] produces two identical ternaries,
// the reordered b/c form and the same operation with a distinct third input.
.macro witness mnemonic
 v_mov_b32_e32 v2, 2
 v_lshlrev_b32_e32 v1, v2, v0
 buffer_load_dwordx4 v[4:7], v1, s[0:3], 0 idxen
 s_waitcnt vmcnt(0)
 \mnemonic v8, v4, v5, v6
 \mnemonic v9, v4, v5, v6
 \mnemonic v10, v4, v6, v5
 \mnemonic v11, v4, v5, v7
 buffer_store_dwordx4 v[8:11], v1, s[4:7], 0 idxen
 s_waitcnt_vscnt null, 0
 s_endpgm
.endm
