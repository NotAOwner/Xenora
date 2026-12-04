// SPDX-License-Identifier: GPL-3.0-or-later
//! CPU block decoder for a bounded subset of BC6H.
//!
//! Source (public): Khronos Data Format Specification 1.3, section 20.2
//! "BC6H" (Tables 121 and 122, unquantization and final unquantization) and
//! section 20.1 (BC7 interpolation, Equation 2 and Table 119); Microsoft,
//! "BC6H Format" (Direct3D 11).
//!
//! Supported: all fourteen defined modes, numbered as Khronos numbers them
//! (Microsoft's modes in brackets). Four single-subset modes: 3 (11, 10-bit
//! endpoints), 7 (12, 11-bit base, 9-bit deltas), 11 (13, 12-bit base, 8-bit
//! deltas) and 15 (14, 16-bit base, 4-bit deltas). Ten two-subset modes:
//! 0 (1, 10-bit base, 5-bit deltas), 1 (2, 7-bit base, 6-bit deltas),
//! 2 (3, 11-bit red base, 5/4/4-bit deltas), 6 (4, 11-bit green base),
//! 10 (5, 11-bit blue base), 14 (6, 9-bit base), 18 (7, 8-bit red base),
//! 22 (8, 8-bit green base), 26 (9, 8-bit blue base) and 30 (10, untransformed
//! 6-bit endpoints), for both signed and unsigned data. Reserved modes 19, 23,
//! 27 and 31 decode to zero as the specification requires.
//!
//! [`Bc6hError::UnsupportedMode`] is retained for source compatibility with
//! the earlier two-subset rejection but the current decoder covers every
//! defined mode, so it is never produced.
//!
//! Output texels are row-major `[r, g, b]` half-float bit patterns; the
//! format's alpha is always 1.0 and is not returned.
//!
//! Final unquantization follows the Khronos text: a negative interpolated
//! value keeps its sign bit even when its magnitude rounds to zero, so -1
//! becomes 0x8000 (-0.0). Microsoft's sample code returns 0x0000 there. This
//! is an open difference between the two public sources, not a hardware fact.

/// Khronos mode numbers this decoder implements: every defined BC6H mode.
pub const BC6H_SUPPORTED_MODES: [u8; 14] = [0, 1, 2, 3, 6, 7, 10, 11, 14, 15, 18, 22, 26, 30];

#[derive(Debug, PartialEq, Eq)]
pub enum Bc6hError {
    /// A mode outside the implemented set, identified by its Khronos mode
    /// number. The current decoder implements every defined mode, so this is
    /// never produced; it is retained for source compatibility.
    UnsupportedMode(u8),
}

/// Returns the block's Khronos mode number: the low two bits when they are
/// below two, otherwise the low five bits.
pub fn bc6h_mode(block: [u8; 16]) -> u8 {
    if block[0] & 3 < 2 {
        block[0] & 3
    } else {
        block[0] & 31
    }
}

/// Decodes an unsigned (UF16) BC6H block.
pub fn decode_bc6h_ufloat(block: [u8; 16]) -> Result<[[u16; 3]; 16], Bc6hError> {
    decode(block, false)
}

/// Decodes a signed (SF16) BC6H block.
pub fn decode_bc6h_sfloat(block: [u8; 16]) -> Result<[[u16; 3]; 16], Bc6hError> {
    decode(block, true)
}

/// Reads the block from its least significant bit upward.
struct Bits {
    bits: u128,
    offset: u32,
}

impl Bits {
    fn take(&mut self, count: u32) -> u32 {
        let value = (self.bits >> self.offset) as u32 & ((1u32 << count) - 1);
        self.offset += count;
        value
    }

    /// `v[high..=low]`, lowest block bit first into bit `low`.
    fn field(&mut self, target: &mut i32, high: u32, low: u32) {
        *target |= (self.take(high - low + 1) << low) as i32;
    }

    /// Table 122's reversed `v[a..b]` with `a < b`: the lowest block bit
    /// lands in bit `b` and each following bit one position lower.
    fn reversed(&mut self, target: &mut i32, low: u32, high: u32) {
        for bit in (low..=high).rev() {
            *target |= (self.take(1) << bit) as i32;
        }
    }
}

/// Endpoint bits, delta bits and whether E1 is stored relative to E0.
fn single_subset(mode: u8) -> Option<(u32, u32, bool)> {
    match mode {
        3 => Some((10, 10, false)),
        7 => Some((11, 9, true)),
        11 => Some((12, 8, true)),
        15 => Some((16, 4, true)),
        _ => None,
    }
}

fn sign_extend(value: i32, bits: u32) -> i32 {
    let shift = 32 - bits;
    (value << shift) >> shift
}

fn unquantize(x: i32, bits: u32, signed: bool) -> i32 {
    if !signed {
        if bits >= 15 {
            x
        } else if x == 0 {
            0
        } else if x == (1 << bits) - 1 {
            0xffff
        } else {
            ((x << 15) + 0x4000) >> (bits - 1)
        }
    } else if bits >= 16 {
        x
    } else {
        let magnitude = x.abs();
        let unq = if magnitude == 0 {
            0
        } else if magnitude >= (1 << (bits - 1)) - 1 {
            0x7fff
        } else {
            ((magnitude << 15) + 0x4000) >> (bits - 1)
        };
        if x < 0 { -unq } else { unq }
    }
}

fn finish(i: i32, signed: bool) -> u16 {
    if !signed {
        ((i * 31) >> 6) as u16
    } else if i < 0 {
        ((((-i) * 31) >> 5) | 0x8000) as u16
    } else {
        ((i * 31) >> 5) as u16
    }
}

const WEIGHTS: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

/// The three-bit index weights shared by every two-subset mode.
const WEIGHTS3: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];

/// Block bit to (value, bit) for each two-subset mode: values 0..11 are
/// R0,G0,B0,R1,G1,B1,R2,G2,B2,R3,G3,B3 and 12 is the partition seed;
/// `[255, 0]` marks a mode bit. Transcribed from the Khronos Data Format
/// Specification 1.3, section 20.2, lower and upper block-bit tables.
/// Block bit to (value, bit) for each two-subset mode: values 0..11 are
/// R0,G0,B0,R1,G1,B1,R2,G2,B2,R3,G3,B3 and 12 is the partition seed;
/// `[255, 0]` marks a mode bit. Transcribed from the Khronos Data Format
/// Specification 1.3, section 20.2, lower and upper block-bit tables.
const TWO_SUBSET_LAYOUTS: [[[u8; 2]; 82]; 10] = [
    // Mode 0.
    [
        [255, 0],
        [255, 0],
        [7, 4],
        [8, 4],
        [11, 4],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [0, 8],
        [0, 9],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [1, 8],
        [1, 9],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [2, 8],
        [2, 9],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [10, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 1.
    [
        [255, 0],
        [255, 0],
        [7, 5],
        [10, 4],
        [10, 5],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [11, 0],
        [11, 1],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [8, 5],
        [11, 2],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [11, 3],
        [11, 5],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [3, 5],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [4, 5],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [5, 5],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [6, 5],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [9, 5],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 2.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [0, 8],
        [0, 9],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [1, 8],
        [1, 9],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [2, 8],
        [2, 9],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [0, 10],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [1, 10],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [2, 10],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 6.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [0, 8],
        [0, 9],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [1, 8],
        [1, 9],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [2, 8],
        [2, 9],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [0, 10],
        [10, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [1, 10],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [2, 10],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [11, 0],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [7, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 10.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [0, 8],
        [0, 9],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [1, 8],
        [1, 9],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [2, 8],
        [2, 9],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [0, 10],
        [8, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [1, 10],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [2, 10],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [11, 1],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [11, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 14.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [0, 8],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [1, 8],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [2, 8],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [10, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 18.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [10, 4],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [11, 2],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [11, 3],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [3, 5],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [6, 5],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [9, 5],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 22.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [11, 0],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [7, 5],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [10, 5],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [10, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [4, 5],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [11, 1],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 26.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [0, 6],
        [0, 7],
        [11, 1],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [1, 6],
        [1, 7],
        [8, 5],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [2, 6],
        [2, 7],
        [11, 5],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [10, 4],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [11, 0],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [5, 5],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [11, 2],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [11, 3],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
    // Mode 30.
    [
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [255, 0],
        [0, 0],
        [0, 1],
        [0, 2],
        [0, 3],
        [0, 4],
        [0, 5],
        [10, 4],
        [11, 0],
        [11, 1],
        [8, 4],
        [1, 0],
        [1, 1],
        [1, 2],
        [1, 3],
        [1, 4],
        [1, 5],
        [7, 5],
        [8, 5],
        [11, 2],
        [7, 4],
        [2, 0],
        [2, 1],
        [2, 2],
        [2, 3],
        [2, 4],
        [2, 5],
        [10, 5],
        [11, 3],
        [11, 5],
        [11, 4],
        [3, 0],
        [3, 1],
        [3, 2],
        [3, 3],
        [3, 4],
        [3, 5],
        [7, 0],
        [7, 1],
        [7, 2],
        [7, 3],
        [4, 0],
        [4, 1],
        [4, 2],
        [4, 3],
        [4, 4],
        [4, 5],
        [10, 0],
        [10, 1],
        [10, 2],
        [10, 3],
        [5, 0],
        [5, 1],
        [5, 2],
        [5, 3],
        [5, 4],
        [5, 5],
        [8, 0],
        [8, 1],
        [8, 2],
        [8, 3],
        [6, 0],
        [6, 1],
        [6, 2],
        [6, 3],
        [6, 4],
        [6, 5],
        [9, 0],
        [9, 1],
        [9, 2],
        [9, 3],
        [9, 4],
        [9, 5],
        [12, 0],
        [12, 1],
        [12, 2],
        [12, 3],
        [12, 4],
    ],
];

const TWO_SUBSET_PARTITIONS: [[u8; 16]; 32] = [
    [0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1],
    [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1],
    [0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1],
    [0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1],
    [0, 0, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 1],
    [0, 0, 1, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 1, 1],
    [0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0, 1, 1, 1, 1],
    [0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0],
    [0, 1, 1, 1, 0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 0],
    [0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, 0],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0],
    [0, 1, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 0, 1],
    [0, 0, 1, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 1, 0, 0],
    [0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 0],
    [0, 0, 1, 1, 0, 1, 1, 0, 0, 1, 1, 0, 1, 1, 0, 0],
    [0, 0, 0, 1, 0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0],
    [0, 1, 1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 1, 1, 1, 0],
    [0, 0, 1, 1, 1, 0, 0, 1, 1, 0, 0, 1, 1, 1, 0, 0],
];

/// Per pattern, the subset-1 anchor texel whose stored index drops its top
/// bit, from the Khronos two-subset anchor index table.
const TWO_SUBSET_ANCHORS: [u8; 32] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2,
];

/// Endpoint precisions, delta precisions and transform use per two-subset
/// mode, from the Microsoft BC6H mode table.
/// One mode's endpoint layout: per-channel endpoint precision, per-channel
/// delta precision, and whether E1..E3 are stored relative to E0.
struct TwoSubsetMode {
    layout: &'static [[u8; 2]; 82],
    prec: [u32; 3],
    deltas: [u32; 3],
    transformed: bool,
}

fn two_subset(mode: u8) -> Option<TwoSubsetMode> {
    let layout = match mode {
        0 => 0,
        1 => 1,
        2 => 2,
        6 => 3,
        10 => 4,
        14 => 5,
        18 => 6,
        22 => 7,
        26 => 8,
        30 => 9,
        _ => return None,
    };
    let (prec, deltas, transformed) = match mode {
        0 => ([10, 10, 10], [5, 5, 5], true),
        1 => ([7, 7, 7], [6, 6, 6], true),
        2 => ([11, 11, 11], [5, 4, 4], true),
        6 => ([11, 11, 11], [4, 5, 4], true),
        10 => ([11, 11, 11], [4, 4, 5], true),
        14 => ([9, 9, 9], [5, 5, 5], true),
        18 => ([8, 8, 8], [6, 5, 5], true),
        22 => ([8, 8, 8], [5, 6, 5], true),
        26 => ([8, 8, 8], [5, 5, 6], true),
        30 => ([6, 6, 6], [6, 6, 6], false),
        _ => unreachable!(),
    };
    Some(TwoSubsetMode {
        layout: &TWO_SUBSET_LAYOUTS[layout],
        prec,
        deltas,
        transformed,
    })
}

/// Scatters the block's mode-region bits into the twelve endpoint values and
/// the partition seed following the mode's Khronos bit table.
fn scatter_two_subset(bits: u128, layout: &[[u8; 2]; 82]) -> ([u32; 12], u8) {
    let mut values = [0u32; 12];
    let mut partition = 0u8;
    for (position, assignment) in layout.iter().enumerate() {
        let (value, bit) = (assignment[0], assignment[1]);
        if value == 255 {
            continue;
        }
        let set = ((bits >> position) & 1) as u32;
        if value == 12 {
            partition |= (set as u8) << bit;
        } else {
            values[value as usize] |= set << bit;
        }
    }
    (values, partition)
}

/// Reads the 46 two-subset index bits: three per texel except the subset-0
/// anchor at texel 0 and the subset-1 anchor of the partition, which store two.
fn two_subset_indices(bits: &mut Bits, partition: u8) -> [u32; 16] {
    let anchor = TWO_SUBSET_ANCHORS[partition as usize];
    let mut indices = [0u32; 16];
    for (texel, index) in indices.iter_mut().enumerate() {
        let count = if texel == 0 || texel == anchor as usize {
            2
        } else {
            3
        };
        *index = bits.take(count);
    }
    indices
}

/// Decodes one two-subset block: scatters the mode's endpoint bits,
/// unquantizes both subset endpoint pairs and interpolates the partitioned
/// three-bit indices.
fn decode_two_subset(mode: u8, block: [u8; 16], signed: bool) -> [[u16; 3]; 16] {
    let TwoSubsetMode {
        layout,
        prec,
        deltas,
        transformed,
    } = two_subset(mode).expect("two-subset mode");
    let raw = u128::from_le_bytes(block);
    let (values, partition) = scatter_two_subset(raw, layout);
    // Stored value order is E0 = R0,G0,B0, then E1..E3 per channel.
    let stored: [[i32; 3]; 4] = std::array::from_fn(|endpoint| {
        [
            values[3 * endpoint] as i32,
            values[3 * endpoint + 1] as i32,
            values[3 * endpoint + 2] as i32,
        ]
    });
    let mut ends = [[[0i32; 3]; 2]; 2];
    for c in 0..3 {
        let mut base = stored[0][c];
        if signed {
            base = sign_extend(base, prec[c]);
        }
        ends[0][0][c] = unquantize(base, prec[c], signed);
        // Deltas 0, 1 and 2 belong to endpt[0].B, endpt[1].A and endpt[1].B.
        for delta in 0..3u8 {
            let mut value = stored[usize::from(1 + delta)][c];
            if transformed || signed {
                value = sign_extend(value, deltas[c]);
            }
            if transformed {
                value = (base + value) & ((1 << prec[c]) - 1);
                if signed {
                    value = sign_extend(value, prec[c]);
                }
            }
            // Delta 0 completes endpoint pair 0, deltas 1 and 2 pair 1.
            ends[usize::from((delta + 1) >> 1)][usize::from((delta + 1) & 1)][c] =
                unquantize(value, prec[c], signed);
        }
    }
    let mut bits = Bits {
        bits: raw,
        offset: 82,
    };
    let indices = two_subset_indices(&mut bits, partition);
    let pattern = &TWO_SUBSET_PARTITIONS[usize::from(partition)];
    let mut texels = [[0u16; 3]; 16];
    for (texel, out) in texels.iter_mut().enumerate() {
        let subset = usize::from(pattern[texel]);
        let w = WEIGHTS3[indices[texel] as usize];
        for c in 0..3 {
            let a = ends[subset][0][c];
            let b = ends[subset][1][c];
            let i = ((64 - w) * a + w * b + 32) >> 6;
            out[c] = finish(i, signed);
        }
    }
    texels
}

fn decode(block: [u8; 16], signed: bool) -> Result<[[u16; 3]; 16], Bc6hError> {
    let mode = bc6h_mode(block);
    if matches!(mode, 19 | 23 | 27 | 31) {
        return Ok([[0; 3]; 16]);
    }
    if single_subset(mode).is_none() {
        return Ok(decode_two_subset(mode, block, signed));
    }
    let (epb, delta, transformed) = single_subset(mode).ok_or(Bc6hError::UnsupportedMode(mode))?;
    let mut bits = Bits {
        bits: u128::from_le_bytes(block),
        offset: 5,
    };
    let mut e0 = [0i32; 3];
    let mut e1 = [0i32; 3];
    for channel in &mut e0 {
        bits.field(channel, 9, 0);
    }
    for c in 0..3 {
        match mode {
            3 => bits.field(&mut e1[c], 9, 0),
            7 => {
                bits.field(&mut e1[c], 8, 0);
                bits.field(&mut e0[c], 10, 10);
            }
            11 => {
                bits.field(&mut e1[c], 7, 0);
                bits.reversed(&mut e0[c], 10, 11);
            }
            _ => {
                bits.field(&mut e1[c], 3, 0);
                bits.reversed(&mut e0[c], 10, 15);
            }
        }
    }
    debug_assert_eq!(bits.offset, 65);
    let mut ends = [[0i32; 3]; 2];
    for c in 0..3 {
        let mut a = e0[c];
        let mut b = e1[c];
        if signed {
            a = sign_extend(a, epb);
        }
        if transformed || signed {
            b = sign_extend(b, delta);
        }
        if transformed {
            b = (a + b) & ((1 << epb) - 1);
            if signed {
                b = sign_extend(b, epb);
            }
        }
        ends[0][c] = unquantize(a, epb, signed);
        ends[1][c] = unquantize(b, epb, signed);
    }
    let mut texels = [[0u16; 3]; 16];
    for (texel, out) in texels.iter_mut().enumerate() {
        // Texel 0 is the anchor: its implicit high index bit is zero.
        let index = bits.take(if texel == 0 { 3 } else { 4 }) as usize;
        let w = WEIGHTS[index];
        for c in 0..3 {
            let i = ((64 - w) * ends[0][c] + w * ends[1][c] + 32) >> 6;
            out[c] = finish(i, signed);
        }
    }
    Ok(texels)
}
