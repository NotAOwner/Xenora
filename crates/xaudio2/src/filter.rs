// SPDX-License-Identifier: GPL-3.0-or-later

//! Voice and send filters.
//!
//! The public XAUDIO2_FILTER_PARAMETERS documentation describes a state
//! variable filter with a low, a band and a high output:
//!
//! ```text
//! Yl(n) = F1 * Yb(n) + Yl(n-1)
//! Yb(n) = F1 * Yh(n) + Yb(n-1)
//! Yh(n) = x(n) - Yl(n) - OneOverQ * Yb(n-1)
//! ```
//!
//! The first line cannot use the new band sample, because that sample depends
//! on the new low sample through the other two lines. Xenora evaluates the
//! lines in the listed order, so the low output reads the previous band sample.
//! At a frequency and a damping of one this makes the low output a pure delay
//! of one sample, which agrees with the documented statement that this setting
//! is equivalent to a bypassed filter.
//!
//! The public documentation names two one-pole filters but publishes no
//! recurrence for them. The recurrence here is a Xenora choice.

use crate::consts::{XAUDIO2_MAX_FILTER_FREQUENCY, XAUDIO2_MAX_FILTER_ONEOVERQ};
use crate::hresult::Error;

/// Largest number of channels one filter processes.
const CHANNELS: usize = 6;

/// A filter state smaller than this magnitude is treated as silence.
pub(crate) const SILENCE: f32 = 1.0e-20;

/// The response a filter selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterType {
    /// LowPassFilter.
    LowPass,
    /// BandPassFilter.
    BandPass,
    /// HighPassFilter.
    HighPass,
    /// NotchFilter.
    Notch,
    /// LowPassOnePoleFilter.
    LowPassOnePole,
    /// HighPassOnePoleFilter.
    HighPassOnePole,
}

impl FilterType {
    /// Reads the public XAUDIO2_FILTER_TYPE value.
    pub fn from_raw(value: u32) -> Result<Self, Error> {
        Ok(match value {
            0 => Self::LowPass,
            1 => Self::BandPass,
            2 => Self::HighPass,
            3 => Self::Notch,
            4 => Self::LowPassOnePole,
            5 => Self::HighPassOnePole,
            _ => return Err(Error::InvalidArg("unknown filter type")),
        })
    }

    /// The public XAUDIO2_FILTER_TYPE value.
    pub fn raw(self) -> u32 {
        match self {
            Self::LowPass => 0,
            Self::BandPass => 1,
            Self::HighPass => 2,
            Self::Notch => 3,
            Self::LowPassOnePole => 4,
            Self::HighPassOnePole => 5,
        }
    }
}

/// The settings of one filter, as in XAUDIO2_FILTER_PARAMETERS.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterParameters {
    /// The selected response.
    pub filter_type: FilterType,
    /// The radian frequency coefficient, `2 * sin(pi * cutoff / rate)` for the
    /// state variable responses.
    pub frequency: f32,
    /// The reciprocal of the resonance. The one-pole responses ignore it.
    pub one_over_q: f32,
}

impl Default for FilterParameters {
    /// The documented defaults, which leave the signal unfiltered.
    fn default() -> Self {
        Self {
            filter_type: FilterType::LowPass,
            frequency: 1.0,
            one_over_q: 1.0,
        }
    }
}

impl FilterParameters {
    /// Checks the documented ranges.
    pub fn validate(&self) -> Result<(), Error> {
        if !(0.0..=XAUDIO2_MAX_FILTER_FREQUENCY).contains(&self.frequency) {
            return Err(Error::InvalidArg("the filter frequency is out of range"));
        }
        if !(self.one_over_q > 0.0 && self.one_over_q <= XAUDIO2_MAX_FILTER_ONEOVERQ) {
            return Err(Error::InvalidArg("the filter damping is out of range"));
        }
        Ok(())
    }

    /// Whether the settings are the documented fully bypassed filter.
    fn is_bypass(&self) -> bool {
        *self == Self::default()
    }
}

/// One filter: its committed settings and its memory for every channel.
#[derive(Debug, Clone, Default)]
pub(crate) struct Filter {
    pub parameters: FilterParameters,
    low: [f32; CHANNELS],
    band: [f32; CHANNELS],
}

fn flush(value: f32) -> f32 {
    if value.abs() < SILENCE { 0.0 } else { value }
}

impl Filter {
    /// Filters interleaved frames in place. The bypass settings leave every
    /// sample untouched but keep the memory current, so that selecting another
    /// response later does not start from stale samples.
    pub fn process(&mut self, samples: &mut [f64], channels: usize) -> Result<(), Error> {
        let FilterParameters {
            filter_type,
            frequency,
            one_over_q,
        } = self.parameters;
        let bypass = self.parameters.is_bypass();
        for frame in samples.chunks_exact_mut(channels) {
            for (channel, sample) in frame.iter_mut().enumerate() {
                let input = narrow(*sample)?;
                let low = &mut self.low[channel];
                let band = &mut self.band[channel];
                let output = match filter_type {
                    FilterType::LowPassOnePole | FilterType::HighPassOnePole => {
                        *low = flush(frequency * input + (1.0 - frequency) * *low);
                        *band = 0.0;
                        if filter_type == FilterType::LowPassOnePole {
                            *low
                        } else {
                            input - *low
                        }
                    }
                    _ => {
                        let next_low = frequency * *band + *low;
                        let high = input - next_low - one_over_q * *band;
                        *low = flush(next_low);
                        *band = flush(frequency * high + *band);
                        match filter_type {
                            FilterType::LowPass => next_low,
                            FilterType::BandPass => *band,
                            FilterType::HighPass => high,
                            _ => next_low + high,
                        }
                    }
                };
                if !output.is_finite() || !low.is_finite() || !band.is_finite() {
                    return Err(Error::InvalidArg("a filter exceeds finite samples"));
                }
                if !bypass {
                    *sample = f64::from(output);
                }
            }
        }
        Ok(())
    }

    /// Forgets every past sample.
    pub fn reset(&mut self) {
        self.low = [0.0; CHANNELS];
        self.band = [0.0; CHANNELS];
    }

    /// Whether silent input could still produce output or change the memory.
    pub fn is_ringing(&self) -> bool {
        self.low.iter().chain(&self.band).any(|value| *value != 0.0)
    }
}

/// Converts a bus sample to the single precision the processing uses.
pub(crate) fn narrow(sample: f64) -> Result<f32, Error> {
    let narrowed = sample as f32;
    if !narrowed.is_finite() {
        return Err(Error::InvalidArg(
            "the audio mix exceeds single precision processing",
        ));
    }
    Ok(narrowed)
}
