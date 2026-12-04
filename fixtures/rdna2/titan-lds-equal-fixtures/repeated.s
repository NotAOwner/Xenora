// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "inputs.inc"
// Reinitialize the same lane-local word so every atomic add sees the
// selected operand pair. The final stored word is the updated result.
.rept 24
    ds_write_b32 v2, v5 offset:192
    s_waitcnt lgkmcnt(0)
    ds_add_f32 v2, v6 offset:192
    s_waitcnt lgkmcnt(0)
.endr
ds_read_b32 v8, v2 offset:192
s_waitcnt lgkmcnt(0)
.include "result.inc"
