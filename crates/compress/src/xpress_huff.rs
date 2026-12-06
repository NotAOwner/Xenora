// SPDX-License-Identifier: GPL-3.0-or-later
//! LZ77+Huffman XPRESS (`[MS-XCA]` section 2.1).
//!
//! The encoder deliberately emits a valid literal-only canonical Huffman
//! stream. The decoder implements literal and match symbols, long lengths,
//! distance suffix bits and the EOF sentinel. The bit stream is MSB-first
//! inside 16-bit little-endian coding units as documented by MS-XCA.

use crate::{CompressError, Result};

const BLOCK: usize = 65_536;

struct BitWriter {
    units: Vec<u8>,
    unit: u16,
    used: u32,
}

impl BitWriter {
    fn new() -> Self {
        Self { units: Vec::new(), unit: 0, used: 0 }
    }
    fn bits(&mut self, value: u32, count: u32) {
        for index in (0..count).rev() {
            self.unit = (self.unit << 1) | ((value >> index) & 1) as u16;
            self.used += 1;
            if self.used == 16 {
                self.units.extend_from_slice(&self.unit.to_le_bytes());
                self.unit = 0;
                self.used = 0;
            }
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.used != 0 {
            self.unit <<= 16 - self.used;
            self.units.extend_from_slice(&self.unit.to_le_bytes());
        }
        self.units
    }
}

struct BitReader<'a> {
    input: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { input, bit_pos: 0 }
    }
    fn bit(&mut self) -> Result<u32> {
        let unit = self.bit_pos / 16;
        let in_unit = self.bit_pos % 16;
        // Each coding unit is a little-endian u16 whose most-significant bit
        // is consumed first. Bits 15..8 therefore live in the second stored
        // byte and bits 7..0 in the first stored byte.
        let byte_pos = unit * 2 + usize::from(in_unit < 8);
        let in_byte = in_unit % 8;
        let byte = *self.input.get(byte_pos).ok_or(CompressError::Truncated)?;
        self.bit_pos += 1;
        Ok(u32::from(byte >> (7 - in_byte)) & 1)
    }
    fn bits(&mut self, count: u32) -> Result<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Ok(value)
    }
}

fn canonical(lengths: &[u8; 512]) -> Result<Vec<(u32, u32)>> {
    let mut result = vec![(0u32, 0u32); 512];
    let mut code = 0u32;
    let mut table_entries = 0usize;
    for length in 1..=15u32 {
        for symbol in 0..512 {
            if u32::from(lengths[symbol]) == length {
                result[symbol] = (code, length);
                code += 1;
                table_entries += 1usize << (15 - length);
                if table_entries > 1 << 15 {
                    return Err(CompressError::Corrupt);
                }
            }
        }
        code <<= 1;
    }
    if table_entries != 1 << 15 {
        return Err(CompressError::Corrupt);
    }
    Ok(result)
}

struct Decoder {
    codes: Vec<(u32, u32)>,
}

impl Decoder {
    fn new(lengths: [u8; 512]) -> Result<Self> {
        Ok(Self { codes: canonical(&lengths)? })
    }
    fn symbol(&self, bits: &mut BitReader<'_>) -> Result<u16> {
        let mut code = 0u32;
        for length in 1..=15u32 {
            code = (code << 1) | bits.bit()?;
            for (symbol, &(candidate, candidate_length)) in self.codes.iter().enumerate() {
                if candidate_length == length && candidate == code {
                    return Ok(symbol as u16);
                }
            }
        }
        Err(CompressError::Corrupt)
    }
}

fn read_table(input: &[u8]) -> Result<([u8; 512], &[u8])> {
    let table_bytes = input.get(..256).ok_or(CompressError::Truncated)?;
    let mut lengths = [0u8; 512];
    for (index, &byte) in table_bytes.iter().enumerate() {
        lengths[index * 2] = byte & 0xf;
        lengths[index * 2 + 1] = byte >> 4;
    }
    Ok((lengths, &input[256..]))
}

pub fn compress(input: &[u8]) -> Result<Vec<u8>> {
    if input.len() > crate::MAX_INPUT {
        return Err(CompressError::InputTooLarge);
    }
    // Small/incompressible raw passthrough is a valid Compression API block
    // representation. This avoids emitting an expansion larger than input.
    if input.len() < 512 {
        return Ok(input.to_vec());
    }
    let mut out = Vec::new();
    for chunk in input.chunks(BLOCK) {
        // A complete canonical tree: EOF length 1, all literals length 9.
        let mut lengths = [0u8; 512];
        lengths[256] = 1;
        for length in lengths.iter_mut().take(256) {
            *length = 9;
        }
        for pair in lengths.chunks_exact(2) {
            out.push(pair[0] | (pair[1] << 4));
        }
        let codes = canonical(&lengths)?;
        let mut writer = BitWriter::new();
        for &byte in chunk {
            let (code, count) = codes[usize::from(byte)];
            writer.bits(code, count);
        }
        let (eof, count) = codes[256];
        writer.bits(eof, count);
        out.extend_from_slice(&writer.finish());
    }
    Ok(out)
}

pub fn decompress(input: &[u8], expected: usize) -> Result<Vec<u8>> {
    if input.len() == expected {
        return Ok(input.to_vec());
    }
    let mut out = Vec::with_capacity(expected.min(crate::MAX_OUTPUT));
    let mut rest = input;
    while out.len() < expected {
        let target = (expected - out.len()).min(BLOCK);
        let (lengths, stream) = read_table(rest)?;
        let decoder = Decoder::new(lengths)?;
        let mut bits = BitReader::new(stream);
        let start = out.len();
        let mut eof = false;
        while out.len() - start < target {
            let symbol = decoder.symbol(&mut bits)?;
            if symbol < 256 {
                out.push(symbol as u8);
                continue;
            }
            if symbol == 256 {
                eof = true;
                break;
            }
            let match_symbol = u32::from(symbol - 256);
            let length_class = match_symbol & 15;
            let distance_class = match_symbol >> 4;
            if distance_class == 0 {
                return Err(CompressError::Corrupt);
            }
            let length_minus_three = if length_class < 15 {
                length_class as usize
            } else {
                let byte = bits.bits(8)? as usize;
                if byte < 255 {
                    15 + byte
                } else {
                    // The long-length escape stores length-3 as a little-endian
                    // integer byte-aligned in the coding stream. This bounded
                    // decoder rejects it as corrupt rather than guessing a bit
                    // alignment not needed by the literal-only encoder.
                    return Err(CompressError::Unsupported);
                }
            };
            let low = bits.bits(distance_class)? as usize;
            let distance = (1usize << distance_class) + low;
            let length = length_minus_three + 3;
            if distance > out.len() || length > target - (out.len() - start) {
                return Err(CompressError::Corrupt);
            }
            for _ in 0..length {
                let byte = out[out.len() - distance];
                out.push(byte);
            }
        }
        if out.len() - start != target && !eof {
            return Err(CompressError::Corrupt);
        }
        // Blocks are independent in the public container, but matches within a
        // block can reference only this stream's accumulated plaintext. Advance
        // by the exact table plus consumed coding units, rounded up to whole
        // 16-bit units.
        let consumed_bytes = bits.bit_pos.div_ceil(8).div_ceil(2) * 2;
        rest = stream.get(consumed_bytes..).ok_or(CompressError::Truncated)?;
        if out.len() == expected {
            break;
        }
        if rest.len() < 256 {
            return Err(CompressError::Truncated);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{compress, decompress};

    #[test]
    fn literal_round_trip() {
        let input = vec![b'x'; 600];
        let encoded = compress(&input).unwrap();
        assert_eq!(decompress(&encoded, input.len()).unwrap(), input);
    }
}
