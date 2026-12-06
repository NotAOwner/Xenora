// SPDX-License-Identifier: GPL-3.0-or-later
//! Bounded LZMS surface.
//!
//! Public Microsoft documentation does not specify the LZMS bitstream in
//! MS-XCA. Xenora therefore does not pretend to implement the adaptive range
//! coder. Compression uses the Compression API's valid stored/unexpanded block
//! representation (compressed size exactly equal to uncompressed size), while
//! compressed LZMS streams are refused explicitly instead of being guessed.

use crate::{CompressError, Result};

pub fn compress(input: &[u8]) -> Result<Vec<u8>> {
    if input.len() > crate::MAX_INPUT {
        return Err(CompressError::InputTooLarge);
    }
    Ok(input.to_vec())
}

pub fn decompress(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    if input.len() == expected {
        return Ok(input.to_vec());
    }
    if input.len() < 4 || input.len() % 2 != 0 {
        return Err(CompressError::Corrupt);
    }
    Err(CompressError::Unsupported)
}
