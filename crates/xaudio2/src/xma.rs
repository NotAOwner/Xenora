// SPDX-License-Identifier: GPL-3.0-or-later

//! XMA2 packet and frame restructuring foundation.
//!
//! XMA2 stores WMA Pro compressed frames inside fixed 2,048-byte packets. Each
//! packet carries a 32-bit big-endian bitstream header describing the number of
//! frames beginning in the packet, the number of leading payload bits belonging
//! to a frame continued from the previous packet, and how many file-order
//! packets to skip before the next packet of the same stream. Frames are
//! bit-packed most-significant-bit first, can span packet boundaries, and begin
//! with a 15-bit length prefix counted in bits including the prefix itself.
//!
//! This module restructures packets into exact frame bitstreams. It performs
//! no audio decoding: the WMA Pro bitstream inside each frame is opaque. The
//! format facts are an original implementation informed by the public
//! reverse-engineered reading in FFmpeg's LGPL `wmaprodec.c`; no code was
//! copied. Correctness evidence is synthetic spec-conformant streams built by
//! the test encoder in this crate, not Xbox encoder output.

use std::fmt;

/// Bytes in one XMA2 packet.
pub const XMA_PACKET_BYTES: usize = 2048;
/// Bits in the packet header.
pub const XMA_PACKET_HEADER_BITS: usize = 32;
/// Payload bits in one packet after the header.
pub const XMA_PACKET_PAYLOAD_BITS: usize = (XMA_PACKET_BYTES * 8) - XMA_PACKET_HEADER_BITS;
/// Width of the frame length prefix and the continuation bit count.
pub const XMA_FRAME_LENGTH_BITS: usize = 15;
/// Maximum streams in one XMA2 data extent.
pub const XMA_MAX_STREAMS: usize = 8;
/// Maximum bytes accepted as one XMA2 data extent.
pub const XMA_MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// Maximum bits in one frame, inherent in the 15-bit length prefix.
pub const XMA_MAX_FRAME_BITS: usize = (1 << XMA_FRAME_LENGTH_BITS) - 1;

/// Errors reported by XMA2 restructuring.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmaError {
    /// The input extent is malformed before packet parsing begins.
    InvalidExtent(&'static str),
    /// A packet header is malformed or inconsistent with the bitstream.
    InvalidPacket(&'static str),
    /// The stream interleave chains are inconsistent.
    InvalidInterleave(&'static str),
    /// The frame bitstream is malformed or inconsistent with the headers.
    InvalidFrames(&'static str),
}

impl fmt::Display for XmaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidExtent(reason) => write!(f, "invalid XMA2 extent: {reason}"),
            Self::InvalidPacket(reason) => write!(f, "invalid XMA2 packet: {reason}"),
            Self::InvalidInterleave(reason) => {
                write!(f, "invalid XMA2 stream interleave: {reason}")
            }
            Self::InvalidFrames(reason) => write!(f, "invalid XMA2 frame bitstream: {reason}"),
        }
    }
}

impl std::error::Error for XmaError {}

/// Result type used by this module.
pub type XmaResult<T> = std::result::Result<T, XmaError>;

/// One parsed XMA2 packet header. All fields are validated for width only;
/// structural consistency is validated against the whole extent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct XmaPacketHeader {
    /// Number of frames whose first bit lies in this packet.
    pub frames_beginning: u8,
    /// Number of leading payload bits belonging to a frame continued from the
    /// previous packet of the same stream.
    pub prev_frame_bits: u16,
    /// File-order packets to skip before the next packet of the same stream.
    pub skip_packets: u8,
}

impl XmaPacketHeader {
    /// Parses the first 32 bits of one packet, most-significant-bit first.
    /// The three reserved bits between the continuation count and the skip
    /// count must be zero because no public evidence assigns them meaning.
    pub fn parse(packet: &[u8]) -> XmaResult<Self> {
        if packet.len() < XMA_PACKET_BYTES {
            return Err(XmaError::InvalidPacket(
                "packet is shorter than 2,048 bytes",
            ));
        }
        let first = packet[0];
        let second = packet[1];
        let third = packet[2];
        let reserved = third & 0x07;
        if reserved != 0 {
            return Err(XmaError::InvalidPacket("reserved header bits are nonzero"));
        }
        Ok(Self {
            frames_beginning: first >> 2,
            prev_frame_bits: (u16::from(first & 0x03) << 13)
                | (u16::from(second) << 5)
                | (u16::from(third) >> 3),
            skip_packets: packet[3],
        })
    }

    /// Serializes the header into its four big-endian bitstream bytes. This is
    /// used by the spec-conformant synthetic test encoder.
    pub fn encode(self) -> [u8; 4] {
        let mut out = [0u8; 4];
        out[0] = (self.frames_beginning << 2) | ((self.prev_frame_bits >> 13) as u8);
        out[1] = (self.prev_frame_bits >> 5) as u8;
        out[2] = ((self.prev_frame_bits as u8) << 3) & 0xf8;
        out[3] = self.skip_packets;
        out
    }
}

/// One restructured frame bitstream. Bits are packed most-significant-bit
/// first exactly as they appear in the continuous stream, beginning with the
/// 15-bit length prefix. `bit_len` counts the prefix; trailing bits in the
/// final byte are zero because they lie outside the frame.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XmaFrame {
    /// Zero-based frame index within its stream.
    pub index: u32,
    /// Total frame bits including the 15-bit length prefix.
    pub bit_len: u16,
    /// Bit-packed frame bytes, ceiling(bit_len / 8) long.
    pub bytes: Vec<u8>,
}

impl XmaFrame {
    /// Reads the declared length prefix back from the frame bytes.
    pub fn declared_bit_len(&self) -> u16 {
        debug_assert!(self.bytes.len() >= 2);
        ((u16::from(self.bytes[0]) << 7) | (u16::from(self.bytes[1]) >> 1)) & 0x7fff
    }
}

/// One fully restructured mono or stereo XMA stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct XmaStream {
    /// Zero-based stream index in the extent.
    pub stream: usize,
    /// File-order packet indexes owned by this stream, in chain order.
    pub packets: Vec<usize>,
    /// Frames reassembled from the continuous payload bitstream.
    pub frames: Vec<XmaFrame>,
}

/// Reads `count` bits at `bit_pos` from a most-significant-bit-first byte
/// slice and returns them right-aligned in a u32. The caller guarantees
/// count <= 32 and the range is in bounds.
fn read_bits(bytes: &[u8], bit_pos: usize, count: usize) -> u32 {
    debug_assert!(count <= 32);
    let mut value = 0u32;
    for offset in 0..count {
        let bit = bit_pos + offset;
        let byte = bytes[bit / 8];
        let set = (byte >> (7 - (bit % 8))) & 1;
        value = (value << 1) | u32::from(set);
    }
    value
}

/// Returns whether every bit in `[start, end)` is zero, scanning whole bytes
/// directly instead of bit by bit.
fn bits_all_zero(bytes: &[u8], start: usize, end: usize) -> bool {
    if start >= end {
        return true;
    }
    for bit in start..end {
        let byte = bytes[bit / 8];
        if (byte >> (7 - (bit % 8))) & 1 != 0 {
            return false;
        }
    }
    true
}

/// Faster whole-byte zero scan used for long padding runs: validates the
/// partial edge bytes bit-exactly and the interior bytes directly.
fn padding_is_zero(bytes: &[u8], start: usize, end: usize) -> bool {
    if start >= end {
        return true;
    }
    let first_byte = start / 8;
    let last_bit = end - 1;
    let last_byte = last_bit / 8;
    if first_byte == last_byte {
        return bits_all_zero(bytes, start, end);
    }
    if !bits_all_zero(bytes, start, (first_byte + 1) * 8) {
        return false;
    }
    if bytes[first_byte + 1..last_byte]
        .iter()
        .any(|&byte| byte != 0)
    {
        return false;
    }
    bits_all_zero(bytes, last_byte * 8, end)
}

/// Copies `count` bits starting at `bit_pos` into a fresh most-significant-bit
/// first byte vector.
fn copy_bits(bytes: &[u8], bit_pos: usize, count: usize) -> Vec<u8> {
    let mut out = vec![0u8; count.div_ceil(8)];
    for offset in 0..count {
        let bit = bit_pos + offset;
        let set = (bytes[bit / 8] >> (7 - (bit % 8))) & 1;
        if set != 0 {
            out[offset / 8] |= 1 << (7 - (offset % 8));
        }
    }
    out
}

/// Fully restructured XMA2 data extent.
pub struct Xma2Data {
    streams: Vec<XmaStream>,
}

impl Xma2Data {
    /// Parses and validates one XMA2 data extent with `num_streams` streams.
    ///
    /// The extent must be a nonempty multiple of 2,048 bytes, consistent with
    /// the block-multiple contract already validated for XMA2WAVEFORMATEX
    /// headers. Every packet header is cross-validated against the actual
    /// frame bitstream: continuation bit counts, per-packet frame-start counts
    /// and interleave chains must all agree before any frame is exposed.
    pub fn parse(data: &[u8], num_streams: usize) -> XmaResult<Self> {
        if data.is_empty() {
            return Err(XmaError::InvalidExtent("the data extent is empty"));
        }
        if data.len() > XMA_MAX_INPUT_BYTES {
            return Err(XmaError::InvalidExtent("the data extent exceeds 64 MiB"));
        }
        if !data.len().is_multiple_of(XMA_PACKET_BYTES) {
            return Err(XmaError::InvalidExtent(
                "the data extent is not a multiple of 2,048 bytes",
            ));
        }
        if num_streams == 0 || num_streams > XMA_MAX_STREAMS {
            return Err(XmaError::InvalidExtent("the stream count is out of range"));
        }
        let packet_count = data.len() / XMA_PACKET_BYTES;
        if packet_count < num_streams {
            return Err(XmaError::InvalidInterleave(
                "fewer packets than streams: every stream needs an initial packet",
            ));
        }

        let mut headers = Vec::with_capacity(packet_count);
        for index in 0..packet_count {
            headers.push(XmaPacketHeader::parse(
                &data[index * XMA_PACKET_BYTES..(index + 1) * XMA_PACKET_BYTES],
            )?);
        }

        let owners = assign_packets(&headers, num_streams)?;
        let mut streams = Vec::with_capacity(num_streams);
        for stream in 0..num_streams {
            let packets: Vec<usize> = owners
                .iter()
                .enumerate()
                .filter_map(|(packet, &owner)| (owner == stream).then_some(packet))
                .collect();
            let frames = reassemble_stream(data, &headers, &packets)?;
            streams.push(XmaStream {
                stream,
                packets,
                frames,
            });
        }
        Ok(Self { streams })
    }

    /// Returns the restructured streams in stream order.
    pub fn streams(&self) -> &[XmaStream] {
        &self.streams
    }
}

/// Assigns every file-order packet to exactly one stream following the public
/// skip-chain rule: stream `s` starts at packet `s`, and a packet whose header
/// skips `k` packets chains to the file-order index `current + 1 + k`.
fn assign_packets(headers: &[XmaPacketHeader], num_streams: usize) -> XmaResult<Vec<usize>> {
    let mut next_index = vec![0usize; num_streams];
    for (stream, slot) in next_index.iter_mut().enumerate() {
        *slot = stream;
    }
    let mut owners = vec![usize::MAX; headers.len()];
    for packet in 0..headers.len() {
        let matches: Vec<usize> = (0..num_streams)
            .filter(|&stream| next_index[stream] == packet)
            .collect();
        let [owner] = matches[..] else {
            return Err(XmaError::InvalidInterleave(
                "packet ownership is ambiguous or missing",
            ));
        };
        owners[packet] = owner;
        next_index[owner] = packet + 1 + usize::from(headers[packet].skip_packets);
    }
    Ok(owners)
}

/// Reassembles one stream's continuous payload bitstream and extracts frames,
/// cross-validating the redundant header facts at every packet boundary.
fn reassemble_stream(
    data: &[u8],
    headers: &[XmaPacketHeader],
    packets: &[usize],
) -> XmaResult<Vec<XmaFrame>> {
    // Concatenate payload bits in chain order. The bit vector is byte-packed
    // because each payload is a whole number of bytes after the 32-bit header.
    let payload_bytes = packets.len() * (XMA_PACKET_BYTES - 4);
    let mut payload = Vec::with_capacity(payload_bytes);
    for &packet in packets {
        let start = packet * XMA_PACKET_BYTES + 4;
        payload.extend_from_slice(&data[start..start + XMA_PACKET_BYTES - 4]);
    }
    let total_bits = payload.len() * 8;

    // Compute the payload bit offset at which each chain packet begins.
    let packet_bit_offset = |chain_index: usize| chain_index * XMA_PACKET_PAYLOAD_BITS;

    let mut frames: Vec<(usize, XmaFrame)> = Vec::new();
    let mut pos = 0usize;
    while pos < total_bits {
        // A frame needs at least its length prefix. Fewer than fifteen
        // trailing bits can only be padding: a zero length prefix is itself
        // fifteen zero bits, so any all-zero tail shorter than that is a
        // truncated padding marker and cannot carry frame data.
        if total_bits - pos < XMA_FRAME_LENGTH_BITS {
            if padding_is_zero(&payload, pos, total_bits) {
                break;
            }
            return Err(XmaError::InvalidFrames(
                "trailing bits are too short for a length prefix or padding",
            ));
        }
        let bit_len = read_bits(&payload, pos, XMA_FRAME_LENGTH_BITS) as usize;
        if bit_len == 0 {
            // End of stream: the zero prefix and every following payload bit
            // in this stream must be zero padding, validated bit-exactly.
            if !padding_is_zero(&payload, pos, total_bits) {
                return Err(XmaError::InvalidFrames(
                    "nonzero payload bits follow the end-of-stream padding",
                ));
            }
            break;
        }
        if bit_len < XMA_FRAME_LENGTH_BITS {
            return Err(XmaError::InvalidFrames(
                "frame length is shorter than its own prefix",
            ));
        }
        if pos + bit_len > total_bits {
            return Err(XmaError::InvalidFrames(
                "frame length overruns the stream bitstream",
            ));
        }
        let frame_start = pos;
        frames.push((
            frame_start,
            XmaFrame {
                index: frames.len() as u32,
                bit_len: bit_len as u16,
                bytes: copy_bits(&payload, pos, bit_len),
            },
        ));
        pos += bit_len;
    }

    if frames.is_empty() {
        return Err(XmaError::InvalidFrames("stream contains no frames"));
    }

    // Cross-validate the redundant header facts packet by packet.
    for (chain_index, &packet) in packets.iter().enumerate() {
        let header = headers[packet];
        let base = packet_bit_offset(chain_index);
        let end = base + XMA_PACKET_PAYLOAD_BITS;

        let mut frame_start_count = 0u8;
        let mut prev_bits_at_base = 0usize;
        for &(start, ref frame) in &frames {
            let frame_end = start + usize::from(frame.bit_len);
            if start >= base && start < end {
                frame_start_count += 1;
            }
            if start < base && frame_end > base {
                // The count covers the leading payload bits of this packet
                // belonging to the continued frame, capped at the packet end.
                prev_bits_at_base = frame_end.min(end) - base;
            }
        }
        if usize::from(header.prev_frame_bits) != prev_bits_at_base {
            return Err(XmaError::InvalidFrames(
                "packet continuation bit count disagrees with the frame bitstream",
            ));
        }
        if header.frames_beginning != frame_start_count {
            return Err(XmaError::InvalidFrames(
                "packet frame-start count disagrees with the frame bitstream",
            ));
        }
    }
    Ok(frames.into_iter().map(|(_, frame)| frame).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_header_round_trips_its_bit_layout() {
        let header = XmaPacketHeader {
            frames_beginning: 0x29,
            prev_frame_bits: 0x5341 & 0x7fff,
            skip_packets: 0xa5,
        };
        assert_eq!(
            XmaPacketHeader::parse(&{
                let mut packet = [0u8; XMA_PACKET_BYTES];
                packet[..4].copy_from_slice(&header.encode());
                packet
            })
            .unwrap(),
            header
        );
    }

    #[test]
    fn reserved_header_bits_are_rejected() {
        let mut packet = [0u8; XMA_PACKET_BYTES];
        packet[2] = 0x01;
        assert!(matches!(
            XmaPacketHeader::parse(&packet),
            Err(XmaError::InvalidPacket(_))
        ));
    }

    #[test]
    fn bit_io_is_most_significant_first() {
        let bytes = [0b1011_0011, 0b0100_0001];
        assert_eq!(read_bits(&bytes, 0, 1), 1);
        assert_eq!(read_bits(&bytes, 1, 3), 0b011);
        assert_eq!(read_bits(&bytes, 4, 8), 0b0011_0100);
        assert_eq!(copy_bits(&bytes, 0, 15), [0b1011_0011, 0b0100_0000]);
        assert_eq!(copy_bits(&bytes, 3, 5), [0b10011 << 3]);
    }
}
