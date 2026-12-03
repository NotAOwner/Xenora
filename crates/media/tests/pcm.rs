// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_media::pcm::{MAX_PCM_BLOCK_FRAMES, PcmError, WavPcmReader};

fn wav_with_chunks(channels: u16, rate: u32, frames: &[i16], extra: &[u8]) -> Vec<u8> {
    let data_size = frames.len() * 2;
    let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
    out.extend_from_slice(extra);
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_size as u32).to_le_bytes());
    for sample in frames {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    let riff = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff.to_le_bytes());
    out
}

fn wav(channels: u16, rate: u32, frames: &[i16]) -> Vec<u8> {
    wav_with_chunks(channels, rate, frames, &[])
}

#[test]
fn repository_fixture_is_canonical_exactly_timed_stereo_pcm() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/media/echo-pcm-48k-stereo.wav");
    let mut reader = WavPcmReader::open(&path).expect("open original PCM fixture");
    assert_eq!(reader.sample_rate(), 48_000);
    assert_eq!(reader.channels(), 2);
    assert_eq!(reader.frame_count(), 9_600);
    assert_eq!(reader.duration_units(), 2_000_000);
    let first = reader.next_block(4_800).unwrap().unwrap();
    assert_eq!(first.first_frame, 0);
    assert_eq!(first.samples.len(), 9_600);
    assert_eq!(reader.position_units(), 1_000_000);
    let second = reader.next_block(4_800).unwrap().unwrap();
    assert_eq!(second.first_frame, 4_800);
    assert!(reader.next_block(1).unwrap().is_none());
}

#[test]
fn unknown_odd_sized_chunks_are_skipped_with_padding() {
    let mut extra = b"JUNK\x03\0\0\0abc\0".to_vec();
    let input = wav_with_chunks(1, 8_000, &[1, -1, 2, -2], &extra);
    let mut reader = WavPcmReader::from_bytes(&input).unwrap();
    assert_eq!(reader.frame_count(), 4);
    assert_eq!(
        reader.next_block(4).unwrap().unwrap().samples,
        [1, -1, 2, -2]
    );
    extra[4] = b'X';
    assert!(matches!(
        WavPcmReader::from_bytes(&wav_with_chunks(1, 8_000, &[1], &extra)),
        Err(PcmError::Invalid(_))
    ));
}

#[test]
fn reset_bounds_and_final_short_block_are_exact() {
    let mut reader = WavPcmReader::from_bytes(&wav(1, 48_000, &[1, 2, 3, 4, 5])).unwrap();
    assert_eq!(reader.next_block(0), Err(PcmError::InvalidBlockSize));
    assert_eq!(
        reader.next_block(MAX_PCM_BLOCK_FRAMES + 1),
        Err(PcmError::InvalidBlockSize)
    );
    assert_eq!(reader.next_block(2).unwrap().unwrap().samples, [1, 2]);
    assert_eq!(reader.next_block(2).unwrap().unwrap().samples, [3, 4]);
    let tail = reader.next_block(2).unwrap().unwrap();
    assert_eq!(tail.first_frame, 4);
    assert_eq!(tail.samples, [5]);
    assert!(reader.next_block(2).unwrap().is_none());
    reader.reset();
    assert_eq!(reader.position_frames(), 0);
    assert_eq!(reader.next_block(1).unwrap().unwrap().samples, [1]);
}

#[test]
fn malformed_format_chunk_and_duplicate_chunks_fail_closed() {
    let mut wrong_channels = wav(3, 48_000, &[0; 6]);
    assert!(matches!(
        WavPcmReader::from_bytes(&wrong_channels),
        Err(PcmError::Invalid(_))
    ));
    wrong_channels[22] = 2;
    wrong_channels[23] = 0;
    let mut wrong_align = wrong_channels.clone();
    wrong_align[32] = 1;
    assert!(matches!(
        WavPcmReader::from_bytes(&wrong_align),
        Err(PcmError::Invalid(_))
    ));

    let mut duplicate = wav(1, 48_000, &[0]);
    let insert_at = 12;
    let fmt = duplicate[insert_at..12 + 8 + 16].to_vec();
    duplicate.splice(insert_at..insert_at, fmt);
    let riff = (duplicate.len() - 8) as u32;
    duplicate[4..8].copy_from_slice(&riff.to_le_bytes());
    assert!(matches!(
        WavPcmReader::from_bytes(&duplicate),
        Err(PcmError::Invalid(_))
    ));
}
