// SPDX-License-Identifier: GPL-3.0-or-later

//! The built-in volume meter: the peak and the root mean square of every
//! channel over one processing pass.

use crate::filter::narrow;
use crate::hresult::Error;

/// Largest number of channels one meter measures.
const CHANNELS: usize = 6;

/// The levels a volume meter reports, one entry per channel.
#[derive(Debug, Clone, PartialEq)]
pub struct MeterLevels {
    /// The largest magnitude of the pass.
    pub peak: Vec<f32>,
    /// The root mean square of the pass.
    pub rms: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Meter {
    /// The processing pass the sums belong to. Segments of one pass add up;
    /// a render outside a pass starts over.
    pass: Option<u64>,
    frames: u64,
    peak: [f32; CHANNELS],
    squares: [f64; CHANNELS],
}

impl Meter {
    /// Measures interleaved frames. The signal is not changed.
    pub fn process(
        &mut self,
        samples: &[f64],
        channels: usize,
        pass: Option<u64>,
    ) -> Result<(), Error> {
        if samples.is_empty() {
            return Ok(());
        }
        if pass.is_none() || pass != self.pass {
            *self = Self {
                pass,
                ..Self::default()
            };
        }
        for frame in samples.chunks_exact(channels) {
            for (channel, sample) in frame.iter().enumerate() {
                let sample = narrow(*sample)?;
                self.peak[channel] = self.peak[channel].max(sample.abs());
                self.squares[channel] += f64::from(sample) * f64::from(sample);
            }
            self.frames += 1;
        }
        Ok(())
    }

    /// The levels of the latest pass, silent before the first one.
    pub fn levels(&self, channels: usize) -> MeterLevels {
        let frames = self.frames.max(1) as f64;
        MeterLevels {
            peak: self.peak[..channels].to_vec(),
            rms: self.squares[..channels]
                .iter()
                .map(|sum| (sum / frames).sqrt() as f32)
                .collect(),
        }
    }

    /// Whether another silent pass would change the reported levels.
    pub fn is_ringing(&self) -> bool {
        self.peak.iter().any(|peak| *peak != 0.0)
    }
}
