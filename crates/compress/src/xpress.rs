// SPDX-License-Identifier: GPL-3.0-or-later
//! Plain LZ77 XPRESS (`[MS-XCA]` section 2.3).
//!
//! The encoder emits a valid literal-only stream. The decoder implements the
//! full public match grammar, including shared length nibbles and long lengths.

use crate::{read_u16le, read_u32le, CompressError, Result};

pub fn compress(input: &[u8]) -> Result<Vec<u8>> {
    if input.len() > crate::MAX_INPUT {
        return Err(CompressError::InputTooLarge);
    }
    let mut out = Vec::with_capacity(input.len() + input.len() / 32 * 4 + 4);
    let mut pos = 0usize;
    while pos < input.len() {
        let flag_pos = out.len();
        out.extend_from_slice(&0u32.to_le_bytes());
        let count = (input.len() - pos).min(32);
        // Literal bits are zero. The specification pads the tail of the final
        // group with one bits; writing the group after shifting the literal
        // count into the most-significant end gives exactly that form.
        let flags = if count == 32 { 0 } else { (1u32 << (32 - count)) - 1 };
        out[flag_pos..flag_pos + 4].copy_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&input[pos..pos + count]);
        pos += count;
    }
    Ok(out)
}

pub fn decompress(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    if input.len() == expected {
        return Ok(input.to_vec());
    }
    let mut out = Vec::with_capacity(expected.min(crate::MAX_OUTPUT));
    let mut pos = 0usize;
    // Length nibbles share bytes pairwise. Consuming the low nibble consumes
    // the byte in the ordinary input cursor; a later long match may then use
    // the saved high nibble.
    let mut saved_half: Option<u8> = None;
    while out.len() < expected {
        let flags = read_u32le(input, pos)?;
        pos += 4;
        for bit in (0..32).rev() {
            if out.len() == expected {
                break;
            }
            if (flags >> bit) & 1 == 0 {
                let byte = *input.get(pos).ok_or(CompressError::Truncated)?;
                pos += 1;
                out.push(byte);
                continue;
            }
            let packed = read_u16le(input, pos)?;
            pos += 2;
            let distance = usize::from(packed >> 3) + 1;
            let length_code = packed & 7;
            let mut length_minus_three = usize::from(length_code);
            if length_code == 7 {
                let nibble = if let Some(byte) = saved_half.take() {
                    usize::from(byte >> 4)
                } else {
                    let byte = *input.get(pos).ok_or(CompressError::Truncated)?;
                    pos += 1;
                    saved_half = Some(byte);
                    usize::from(byte & 0xf)
                };
                if nibble < 15 {
                    length_minus_three += nibble;
                } else {
                    length_minus_three += 15;
                    let byte = usize::from(*input.get(pos).ok_or(CompressError::Truncated)?);
                    pos += 1;
                    if byte < 255 {
                        length_minus_three += byte;
                    } else {
                        let short = usize::from(read_u16le(input, pos)?);
                        pos += 2;
                        length_minus_three = if short == 0 {
                            usize::try_from(read_u32le(input, pos)?).map_err(|_| CompressError::OutputTooLarge)?
                        } else {
                            short
                        };
                    }
                }
            }
            let length = length_minus_three.checked_add(3).ok_or(CompressError::OutputTooLarge)?;
            if distance == 0 || distance > out.len() || length > expected - out.len() {
                return Err(CompressError::Corrupt);
            }
            for _ in 0..length {
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{compress, decompress};

    #[test]
    fn documented_alphabet_vector() {
        let input = b"abcdefghijklmnopqrstuvwxyz";
        let encoded = compress(input).unwrap();
        let mut expected = vec![0x3f, 0, 0, 0];
        expected.extend_from_slice(input);
        assert_eq!(encoded, expected);
        assert_eq!(decompress(&encoded, input.len()).unwrap(), input);
    }

    #[test]
    fn documented_long_match_vector() {
        let encoded = [0xff, 0xff, 0xff, 0x1f, b'a', b'b', b'c', 0x17, 0x00, 0x0f, 0xff, 0x26, 0x01];
        let out = decompress(&encoded, 300).unwrap();
        assert_eq!(out.len(), 300);
        assert!(out.chunks(3).all(|c| c == b"abc"));
    }
}
