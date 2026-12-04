// SPDX-License-Identifier: GPL-3.0-or-later
.text
.include "inputs.inc"
.include "returning.inc"
ds_read_b32 v8, v2 offset:192
s_waitcnt lgkmcnt(0)
.include "result.inc"
