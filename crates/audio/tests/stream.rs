// SPDX-License-Identifier: GPL-3.0-or-later

//! Stream positions, capture packets and the synthetic capture signal.

use xenora_audio::{
    AudioError, CaptureQueue, MAX_SYNTHETIC_FRAMES, PERIOD_FRAMES, StreamClock, SyntheticSource,
};

#[test]
fn clock_keeps_its_position_when_frozen_and_only_reset_rewinds_it() {
    let mut clock = StreamClock::default();
    assert_eq!(clock.read(7), (0, 7));
    clock.advance(480, 100);
    assert_eq!(clock.read(150), (480, 100));
    // An underrun period moves nothing but is still when the position was seen.
    clock.advance(0, 200);
    assert_eq!(clock.read(250), (480, 200));
    clock.freeze();
    assert_eq!(clock.read(900), (480, 900));
    clock.advance(20, 1_000);
    clock.skip(960);
    assert_eq!(clock.read(1_100), (1_460, 1_100));
    clock.reset();
    assert_eq!(clock.read(1_200), (0, 1_200));
}

#[test]
fn capture_queue_loses_the_newest_packet_and_marks_the_next_one() {
    let mut queue = CaptureQueue::new(2 * PERIOD_FRAMES);
    let packet = vec![[0.25, -0.25]; PERIOD_FRAMES];
    let silence = vec![[0.0, -0.0]; PERIOD_FRAMES];
    // A transition before anything was recorded is not a gap.
    queue.interrupt();
    assert!(queue.record(&packet, 0, 1));
    assert!(queue.record(&silence, 480, 2));
    assert!(!queue.record(&packet, 960, 3));
    assert_eq!(queue.queued_frames(), 960);
    let first = queue.front().unwrap();
    assert!(!first.silent && !first.discontinuity);
    assert_eq!((first.position, first.timestamp), (0, 1));
    queue.pop().unwrap();
    assert!(queue.record(&packet, 1_440, 4));
    let second = queue.pop().unwrap();
    assert!(second.silent && !second.discontinuity);
    let third = queue.pop().unwrap();
    assert!(third.discontinuity);
    assert_eq!(third.position, 1_440);
    assert_eq!(queue.queued_frames(), 0);
}

#[test]
fn capture_queue_marks_transitions_and_clear_forgets_them() {
    let mut queue = CaptureQueue::new(PERIOD_FRAMES);
    assert!(queue.record(&[], 0, 0));
    assert!(queue.front().is_none());
    assert!(queue.record(&[[0.5, 0.5]], 0, 0));
    queue.pop().unwrap();
    queue.interrupt();
    assert!(queue.record(&[[0.5, 0.5]], 1, 0));
    assert!(queue.pop().unwrap().discontinuity);
    queue.lose();
    queue.clear();
    queue.interrupt();
    assert!(queue.record(&[[0.5, 0.5]], 0, 0));
    assert!(!queue.pop().unwrap().discontinuity);
}

#[test]
fn synthetic_signal_is_bounded_validated_and_silent_past_its_end() {
    let mut source = SyntheticSource::default();
    assert_eq!(source.take(2), [[0.0; 2]; 2]);
    source
        .load(&[0.5, -0.5, 0.25, -0.25, 0.125, -0.125])
        .unwrap();
    assert_eq!(source.load(&[1.0]), Err(AudioError::IncompleteFrame));
    assert_eq!(
        source.load(&[f32::INFINITY, 0.0]),
        Err(AudioError::NonFiniteSample)
    );
    assert_eq!(
        source.load(&vec![0.0; (MAX_SYNTHETIC_FRAMES + 1) * 2]),
        Err(AudioError::SourceTooLong)
    );
    // Rejected signals left the first one in place.
    assert_eq!(source.remaining_frames(), 3);
    assert_eq!(source.take(1), [[0.5, -0.5]]);
    source.discard(1);
    assert_eq!(source.take(3), [[0.125, -0.125], [0.0; 2], [0.0; 2]]);
    source.discard(u64::MAX);
    source.load(&vec![0.0; MAX_SYNTHETIC_FRAMES * 2]).unwrap();
    assert_eq!(source.remaining_frames(), MAX_SYNTHETIC_FRAMES);
}
