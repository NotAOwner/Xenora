// SPDX-License-Identifier: GPL-3.0-or-later
// Direct readback of the returned old word.
.text
.include "titan-lds-zero-dynamic-prefix.inc"
v_mov_b32_e32 v8, v5
.include "titan-lds-zero-dynamic-tail.inc"
