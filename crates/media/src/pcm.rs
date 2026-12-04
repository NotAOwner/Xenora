// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded PCM reader for original uncompressed WAV media.
//!
//! This is a host-side media primitive, not a Windows Media Foundation object.
//! It accepts canonical little-endian PCM16 RIFF/WAVE files and exposes exact
//! frame positions in the same 100-nanosecond units as the synchronizer.

use std::fmt;
use std::fs;
use std::path::Path;

use crate::MEDIA_UNITS_PER_SECOND;

/// Maximum input file size accepted by the bounded reader.
pub const MAX_WAV_INPUT_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum frames returned by one read call.
pub const MAX_PCM_BLOCK_FRAMES: usize = 480_000;

/// PCM reader errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PcmError {
    /// The file could not be read.
    Io(&'static str),
    /// The input is not a supported canonical PCM16 RIFF/WAVE stream.
    Invalid(&'static str),
    /// The requested block size is outside the supported bound.
    InvalidBlockSize,
}

impl fmt::Display for PcmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(reason) => write!(f, "PCM file error: {reason}"),
            Self::Invalid(reason) => write!(f, "invalid PCM/WAVE stream: {reason}"),
            Self::InvalidBlockSize => f.write_str("PCM block size must be 1..=480000 frames"),
        }
    }
}

impl std::error::Error for PcmError {}

fn u16le(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().expect("validated u16"))
}

fn u32le(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("validated u32"))
}

#[derive(Clone, Debug)]
struct Format {
    channels: u16,
    sample_rate: u32,
    block_align: u16,
}

fn parse_format(bytes: &[u8]) -> Result<Format, PcmError> {
    if bytes.len() < 16 {
        return Err(PcmError::Invalid("fmt chunk is truncated"));
    }
    if u16le(bytes, 0) != 1 {
        return Err(PcmError::Invalid(
            "only uncompressed integer PCM is supported",
        ));
    }
    let channels = u16le(bytes, 2);
    if !matches!(channels, 1 | 2) {
        return Err(PcmError::Invalid("only mono and stereo PCM are supported"));
    }
    let sample_rate = u32le(bytes, 4);
    if !(8_000..=384_000).contains(&sample_rate) {
        return Err(PcmError::Invalid(
            "sample rate is outside the supported bound",
        ));
    }
    let byte_rate = u32le(bytes, 8);
    let block_align = u16le(bytes, 12);
    let bits = u16le(bytes, 14);
    if bits != 16 {
        return Err(PcmError::Invalid("only 16-bit PCM is supported"));
    }
    if block_align != channels * 2 {
        return Err(PcmError::Invalid(
            "PCM block alignment does not match its format",
        ));
    }
    if byte_rate != sample_rate * u32::from(block_align) {
        return Err(PcmError::Invalid("PCM byte rate does not match its format"));
    }
    Ok(Format {
        channels,
        sample_rate,
        block_align,
    })
}

fn parse_wav(bytes: &[u8]) -> Result<(Format, &[u8]), PcmError> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(PcmError::Invalid("missing RIFF/WAVE header"));
    }
    let riff_size = u32le(bytes, 4) as usize;
    if riff_size + 8 != bytes.len() {
        return Err(PcmError::Invalid("RIFF size does not match the file size"));
    }
    let mut offset = 12;
    let mut format = None;
    let mut data = None;
    while offset < bytes.len() {
        if bytes.len() - offset < 8 {
            return Err(PcmError::Invalid("chunk header is truncated"));
        }
        let id = &bytes[offset..offset + 4];
        let size = u32le(bytes, offset + 4) as usize;
        offset += 8;
        if size > bytes.len() - offset {
            return Err(PcmError::Invalid("chunk payload is truncated"));
        }
        match id {
            b"fmt " => {
                if format.is_some() {
                    return Err(PcmError::Invalid("duplicate fmt chunk"));
                }
                format = Some(parse_format(&bytes[offset..offset + size])?);
            }
            b"data" => {
                if data.is_some() {
                    return Err(PcmError::Invalid("duplicate data chunk"));
                }
                data = Some(&bytes[offset..offset + size]);
            }
            _ => {}
        }
        offset += size + (size & 1);
        if offset > bytes.len() {
            return Err(PcmError::Invalid("chunk padding exceeds the file"));
        }
    }
    let format = format.ok_or(PcmError::Invalid("missing fmt chunk"))?;
    let data = data.ok_or(PcmError::Invalid("missing data chunk"))?;
    if !data.len().is_multiple_of(usize::from(format.block_align)) {
        return Err(PcmError::Invalid("PCM data ends inside a frame"));
    }
    Ok((format, data))
}

/// One bounded block of interleaved PCM16 samples.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PcmBlock {
    /// Zero-based frame index of the first frame in the stream.
    pub first_frame: u64,
    /// Interleaved signed PCM16 samples.
    pub samples: Vec<i16>,
}

impl PcmBlock {
    /// Number of frames in the block.
    pub fn frames(&self, channels: u16) -> usize {
        self.samples.len() / usize::from(channels)
    }
}

/// Bounded in-memory PCM reader. The complete original file is validated before
/// the first sample is exposed.
pub struct WavPcmReader {
    format: Format,
    pcm: Vec<i16>,
    frame_count: u64,
    position: u64,
}

impl WavPcmReader {
    /// Opens and validates a local canonical PCM16 WAV file.
    pub fn open(path: &Path) -> Result<Self, PcmError> {
        let metadata = fs::metadata(path).map_err(|_| PcmError::Io("cannot stat input file"))?;
        if !metadata.is_file() {
            return Err(PcmError::Io("input is not a regular file"));
        }
        if metadata.len() > MAX_WAV_INPUT_BYTES {
            return Err(PcmError::Invalid("input exceeds the 64 MiB bound"));
        }
        let bytes = fs::read(path).map_err(|_| PcmError::Io("cannot read input file"))?;
        Self::from_bytes(&bytes)
    }

    /// Validates one in-memory WAV stream. This is useful for deterministic tests.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PcmError> {
        if bytes.len() as u64 > MAX_WAV_INPUT_BYTES {
            return Err(PcmError::Invalid("input exceeds the 64 MiB bound"));
        }
        let (format, data) = parse_wav(bytes)?;
        let frames = data.len() / usize::from(format.block_align);
        let mut pcm = Vec::new();
        pcm.try_reserve_exact(data.len() / 2)
            .map_err(|_| PcmError::Invalid("cannot allocate bounded PCM copy"))?;
        for sample in data.as_chunks::<2>().0 {
            pcm.push(i16::from_le_bytes(*sample));
        }
        Ok(Self {
            format,
            pcm,
            frame_count: frames as u64,
            position: 0,
        })
    }

    /// Stream sample rate in hertz.
    pub fn sample_rate(&self) -> u32 {
        self.format.sample_rate
    }

    /// Stream channel count.
    pub fn channels(&self) -> u16 {
        self.format.channels
    }

    /// Total frames in the stream.
    pub fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Stream duration in 100-nanosecond units, computed with exact integer arithmetic.
    pub fn duration_units(&self) -> u64 {
        (self.frame_count as u128 * u128::from(MEDIA_UNITS_PER_SECOND)
            / u128::from(self.sample_rate())) as u64
    }

    /// Current read position in frames.
    pub fn position_frames(&self) -> u64 {
        self.position
    }

    /// Current read position in 100-nanosecond units.
    pub fn position_units(&self) -> u64 {
        (self.position as u128 * u128::from(MEDIA_UNITS_PER_SECOND)
            / u128::from(self.sample_rate())) as u64
    }

    /// Rewinds to the start of the stream.
    pub fn reset(&mut self) {
        self.position = 0;
    }

    /// Reads the next complete block. A short final block is returned once;
    /// `None` means end of stream.
    pub fn next_block(&mut self, max_frames: usize) -> Result<Option<PcmBlock>, PcmError> {
        if max_frames == 0 || max_frames > MAX_PCM_BLOCK_FRAMES {
            return Err(PcmError::InvalidBlockSize);
        }
        if self.position == self.frame_count {
            return Ok(None);
        }
        let remaining = self.frame_count - self.position;
        let frames = remaining.min(max_frames as u64);
        let channels = usize::from(self.channels());
        let start = self.position as usize * channels;
        let end = start + frames as usize * channels;
        let block = PcmBlock {
            first_frame: self.position,
            samples: self.pcm[start..end].to_vec(),
        };
        self.position += frames;
        Ok(Some(block))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, rate: u32, samples: &[i16]) -> Vec<u8> {
        let data_size = samples.len() * 2;
        let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&channels.to_le_bytes());
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
        out.extend_from_slice(&(channels * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data_size as u32).to_le_bytes());
        for sample in samples {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        let riff = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff.to_le_bytes());
        out
    }

    #[test]
    fn canonical_pcm_stream_exposes_exact_positions_and_blocks() {
        let input = [0, 100, -100, 200, -200, 300, -300, 400];
        let mut reader = WavPcmReader::from_bytes(&wav(2, 48_000, &input)).unwrap();
        assert_eq!(reader.sample_rate(), 48_000);
        assert_eq!(reader.channels(), 2);
        assert_eq!(reader.frame_count(), 4);
        assert_eq!(reader.duration_units(), 833);
        let first = reader.next_block(3).unwrap().unwrap();
        assert_eq!(first.first_frame, 0);
        assert_eq!(first.samples, input[..6]);
        assert_eq!(reader.position_frames(), 3);
        assert_eq!(reader.position_units(), 625);
        let last = reader.next_block(3).unwrap().unwrap();
        assert_eq!(last.first_frame, 3);
        assert_eq!(last.samples, input[6..]);
        assert!(reader.next_block(3).unwrap().is_none());
    }

    #[test]
    fn malformed_pcm_is_rejected_before_exposure() {
        assert!(matches!(
            WavPcmReader::from_bytes(b"not wave"),
            Err(PcmError::Invalid(_))
        ));
        let mut compressed = wav(2, 48_000, &[0; 2]);
        compressed[20] = 3;
        assert!(matches!(
            WavPcmReader::from_bytes(&compressed),
            Err(PcmError::Invalid(_))
        ));
        let mut truncated = wav(2, 48_000, &[0; 2]);
        truncated.pop();
        assert!(matches!(
            WavPcmReader::from_bytes(&truncated),
            Err(PcmError::Invalid(_))
        ));
    }
}
