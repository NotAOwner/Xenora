// SPDX-License-Identifier: GPL-3.0-or-later
// Readback XOR of returned old and updated words.
.text
.include "titan-lds-zero-dynamic-prefix.inc"
v_xor_b32_e32 v8, v5, v8
.include "titan-lds-zero-dynamic-tail.inc"
