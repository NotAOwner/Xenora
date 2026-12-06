// SPDX-License-Identifier: GPL-3.0-or-later

//! Bookkeeping for one 48 kHz endpoint stream: its device position, the
//! packets a capture stream has recorded and a finite synthetic capture signal.
//! Nothing here reads a clock or touches hardware. The caller owns the device
//! period and supplies the time.

use std::collections::VecDeque;

use crate::{AudioError, CHANNELS};

/// Frames in one 10 ms device period at 48 kHz.
pub const PERIOD_FRAMES: usize = 480;
/// Longest synthetic capture signal: ten seconds at 48 kHz.
pub const MAX_SYNTHETIC_FRAMES: usize = 480_000;

/// Position of one stream on its device clock, in frames since the last reset.
/// Timestamps are readings of whatever monotonic counter the caller uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamClock {
    position: u64,
    recorded: Option<u64>,
}

impl StreamClock {
    /// Frames the device has moved this stream.
    pub fn position(&self) -> u64 {
        self.position
    }

    /// Move the stream by `frames` in a device period observed at `now`. A
    /// period which moved nothing still records when the position was seen.
    pub fn advance(&mut self, frames: u64, now: u64) {
        self.position = self.position.saturating_add(frames);
        self.recorded = Some(now);
    }

    /// Move past frames of periods the device never observed.
    pub fn skip(&mut self, frames: u64) {
        self.position = self.position.saturating_add(frames);
        self.recorded = None;
    }

    /// The position and the time it was recorded. Without a recorded time, as
    /// after a stop or before the first period, the reading is taken at `now`.
    pub fn read(&self, now: u64) -> (u64, u64) {
        (self.position, self.recorded.unwrap_or(now))
    }

    /// Keep the position and forget its time, as a stop or start does.
    pub fn freeze(&mut self) {
        self.recorded = None;
    }

    /// Return to the start of the stream.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// One device period recorded by a capture stream.
#[derive(Debug, Clone, PartialEq)]
pub struct CapturePacket {
    /// Stereo frames in stream order.
    pub frames: Vec<[f32; 2]>,
    /// Device position of the first frame.
    pub position: u64,
    /// Counter reading of the device period that recorded the packet.
    pub timestamp: u64,
    /// Every sample is zero.
    pub silent: bool,
    /// The packet does not follow on from the one recorded before it.
    pub discontinuity: bool,
}

/// A bounded queue of captured packets. A packet which does not fit is lost,
/// so the oldest packet a client may be reading is never replaced, and the
/// next accepted packet is marked as a discontinuity.
#[derive(Debug)]
pub struct CaptureQueue {
    capacity: usize,
    queued: usize,
    packets: VecDeque<CapturePacket>,
    offered: bool,
    gap: bool,
}

impl CaptureQueue {
    /// An empty queue holding at most `capacity_frames` frames.
    pub fn new(capacity_frames: usize) -> Self {
        Self {
            capacity: capacity_frames,
            queued: 0,
            packets: VecDeque::new(),
            offered: false,
            gap: false,
        }
    }

    /// Record one packet. Returns false when there was no room for it.
    /// An empty slice records nothing.
    pub fn record(&mut self, frames: &[[f32; 2]], position: u64, timestamp: u64) -> bool {
        if frames.is_empty() {
            return true;
        }
        self.offered = true;
        if frames.len() > self.capacity - self.queued {
            self.gap = true;
            return false;
        }
        self.queued += frames.len();
        self.packets.push_back(CapturePacket {
            frames: frames.to_vec(),
            position,
            timestamp,
            silent: frames.iter().flatten().all(|sample| *sample == 0.0),
            discontinuity: std::mem::take(&mut self.gap),
        });
        true
    }

    /// The stream changed state. The next packet is a discontinuity if the
    /// stream had recorded anything before.
    pub fn interrupt(&mut self) {
        self.gap |= self.offered;
    }

    /// The device lost data. The next packet is a discontinuity.
    pub fn lose(&mut self) {
        self.gap = true;
    }

    /// The oldest packet, which stays queued.
    pub fn front(&self) -> Option<&CapturePacket> {
        self.packets.front()
    }

    /// Remove the oldest packet.
    pub fn pop(&mut self) -> Option<CapturePacket> {
        let packet = self.packets.pop_front()?;
        self.queued -= packet.frames.len();
        Some(packet)
    }

    /// Frames held in all queued packets.
    pub fn queued_frames(&self) -> usize {
        self.queued
    }

    /// Discard every packet and the history that marks discontinuities.
    pub fn clear(&mut self) {
        *self = Self::new(self.capacity);
    }
}

/// A finite stereo signal standing in for a capture device. It is empty until
/// loaded and silent past its end. No host microphone is involved.
#[derive(Debug, Default)]
pub struct SyntheticSource {
    frames: VecDeque<[f32; 2]>,
}

impl SyntheticSource {
    /// Replace the signal with interleaved stereo samples. A rejected signal
    /// leaves the previous one in place.
    pub fn load(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        if !samples.len().is_multiple_of(CHANNELS) {
            return Err(AudioError::IncompleteFrame);
        }
        if samples.len() / CHANNELS > MAX_SYNTHETIC_FRAMES {
            return Err(AudioError::SourceTooLong);
        }
        if samples.iter().any(|sample| !sample.is_finite()) {
            return Err(AudioError::NonFiniteSample);
        }
        self.frames = samples.as_chunks::<CHANNELS>().0.iter().copied().collect();
        Ok(())
    }

    /// Take the next `count` frames, padding with silence.
    pub fn take(&mut self, count: usize) -> Vec<[f32; 2]> {
        let available = count.min(self.frames.len());
        let mut frames: Vec<_> = self.frames.drain(..available).collect();
        frames.resize(count, [0.0; CHANNELS]);
        frames
    }

    /// Drop frames which passed while nothing could record them.
    pub fn discard(&mut self, count: u64) {
        let count = usize::try_from(count)
            .unwrap_or(usize::MAX)
            .min(self.frames.len());
        self.frames.drain(..count);
    }

    /// Frames of signal left before silence.
    pub fn remaining_frames(&self) -> usize {
        self.frames.len()
    }
}
