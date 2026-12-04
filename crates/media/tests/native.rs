// SPDX-License-Identifier: GPL-3.0-or-later

use std::path::Path;

use xenora_media::native::{NativeMediaError, NativeVideoDecoder};
use xenora_media::pcm::WavPcmReader;
use xenora_media::{AvSynchronizer, LoopMode, SyncAction, SyncConfig, TimestampedFrame};

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/media")
        .join(name)
}

#[test]
fn videotoolbox_hardware_decodes_original_frames_with_exact_av_timing() {
    let mut decoder = NativeVideoDecoder::open(&fixture("echo-h264-16x16-6f.mov")).unwrap();
    let mut pcm = WavPcmReader::open(&fixture("echo-pcm-48k-stereo.wav")).unwrap();
    assert_eq!(pcm.frame_count(), 9_600);
    assert_eq!(pcm.duration_units(), 2_000_000);

    let sync = AvSynchronizer::new(
        48_000,
        2_000_000,
        SyncConfig {
            queue_capacity: 8,
            late_tolerance_units: 0,
            loop_mode: LoopMode::Once,
        },
    )
    .unwrap();

    let mut audio_samples = 0u64;
    for index in 0..6u64 {
        let frame = decoder
            .next_frame()
            .unwrap()
            .expect("fixture frame missing");
        assert!(decoder.hardware_verified());
        assert_eq!(decoder.width(), 16);
        assert_eq!(decoder.height(), 16);
        assert_eq!(frame.width(), 16);
        assert_eq!(frame.height(), 16);
        assert!(frame.has_io_surface());
        assert_eq!(frame.presentation_units(), index * 10_000_000 / 30);
        assert_eq!(frame.duration_units(), 333_333);

        // Every 30 Hz frame is exactly 1,600 samples at 48 kHz. Advance the
        // audio master only up to the frame boundary before evaluation.
        while pcm.position_frames() < index * 1_600 {
            pcm.next_block(1_600)
                .unwrap()
                .expect("PCM boundary missing");
        }
        let target_samples = index * 1_600;
        if target_samples > audio_samples {
            sync.advance_audio_samples(target_samples - audio_samples)
                .unwrap();
            audio_samples = target_samples;
        }
        sync.push_frame(TimestampedFrame {
            id: index,
            pts_units: frame.presentation_units(),
            duration_units: frame.duration_units(),
        })
        .unwrap();
        assert_eq!(
            sync.evaluate().unwrap(),
            SyncAction::Present {
                frame_id: index,
                late_by_units: 0
            },
            "frame {index} must be frame-exact on the audio clock"
        );
    }
    assert!(decoder.next_frame().unwrap().is_none());
}

#[test]
fn native_decoder_rejects_wrong_file_shape_before_decode() {
    assert!(matches!(
        NativeVideoDecoder::open(&fixture("echo-pcm-48k-stereo.wav")),
        Err(NativeMediaError::Unsupported(_))
    ));
    assert!(matches!(
        NativeVideoDecoder::open(&fixture("missing.mov")),
        Err(NativeMediaError::Input(_))
    ));
}
