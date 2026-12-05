// SPDX-License-Identifier: GPL-3.0-or-later

//! The built-in reverb: its public parameters and an original delay network.
//!
//! The parameter names, ranges and units follow the public
//! XAUDIO2FX_REVERB_PARAMETERS documentation. The signal processing is a
//! Xenora design built from textbook feedback comb and all-pass sections. It
//! does not reproduce the output of any other reverb.
//!
//! For every input channel a room filter feeds one delay line. Each wet output
//! takes an early reflection from that line after the reflections delay and a
//! late field after the further reverb delay: four damped feedback combs
//! followed by two all-pass sections.

use crate::consts::{XAUDIO2FX_REVERB_MAX_FRAMERATE, XAUDIO2FX_REVERB_MIN_FRAMERATE};
use crate::filter::{SILENCE, narrow};
use crate::hresult::Error;

/// The sampling rate the documented time parameters are relative to.
const REFERENCE_RATE: f64 = 48_000.0;

const MAX_REFLECTIONS_DELAY: u32 = 300;
const MAX_REVERB_DELAY: u8 = 85;
const MAX_REAR_DELAY: u8 = 5;

/// Comb delays in milliseconds for the largest room.
const COMB_MS: [f64; 4] = [29.7, 37.1, 41.1, 43.7];
/// Extra comb delay per wet output, which keeps the outputs apart.
const COMB_SPREAD_MS: f64 = 0.53;
const EARLY_ALLPASS_MS: [f64; 2] = [4.1, 1.3];
const LATE_ALLPASS_MS: [f64; 2] = [5.0, 1.7];
const ALLPASS_SPREAD_MS: f64 = 0.11;
/// All-pass coefficient at the largest diffusion setting.
const MAX_DIFFUSION: f32 = 0.6;
/// Upper bound of a comb loop gain, so that very long decays stay stable.
const MAX_FEEDBACK: f64 = 0.999_99;

/// The settings of the built-in reverb, as in XAUDIO2FX_REVERB_PARAMETERS.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)] // The fields carry the names of the public structure.
pub struct ReverbParameters {
    pub wet_dry_mix: f32,
    pub reflections_delay: u32,
    pub reverb_delay: u8,
    pub rear_delay: u8,
    pub side_delay: u8,
    pub position_left: u8,
    pub position_right: u8,
    pub position_matrix_left: u8,
    pub position_matrix_right: u8,
    pub early_diffusion: u8,
    pub late_diffusion: u8,
    pub low_eq_gain: u8,
    pub low_eq_cutoff: u8,
    pub high_eq_gain: u8,
    pub high_eq_cutoff: u8,
    pub room_filter_freq: f32,
    pub room_filter_main: f32,
    pub room_filter_hf: f32,
    pub reflections_gain: f32,
    pub reverb_gain: f32,
    pub decay_time: f32,
    pub density: f32,
    pub room_size: f32,
    pub disable_late_field: bool,
}

impl Default for ReverbParameters {
    /// The published default values.
    fn default() -> Self {
        Self {
            wet_dry_mix: 100.0,
            reflections_delay: 5,
            reverb_delay: 5,
            rear_delay: 5,
            side_delay: 5,
            position_left: 6,
            position_right: 6,
            position_matrix_left: 27,
            position_matrix_right: 27,
            early_diffusion: 8,
            late_diffusion: 8,
            low_eq_gain: 8,
            low_eq_cutoff: 4,
            high_eq_gain: 8,
            high_eq_cutoff: 4,
            room_filter_freq: 5000.0,
            room_filter_main: 0.0,
            room_filter_hf: 0.0,
            reflections_gain: 0.0,
            reverb_gain: 0.0,
            decay_time: 1.0,
            density: 100.0,
            room_size: 100.0,
            disable_late_field: false,
        }
    }
}

impl ReverbParameters {
    /// The size of the packed public structure in bytes.
    pub const SIZE: usize = 57;

    /// Decodes the packed public structure. Ranges are checked separately.
    pub fn parse(bytes: &[u8; Self::SIZE]) -> Self {
        let word = |at: usize| u32::from_le_bytes(*bytes[at..].first_chunk().expect("in range"));
        let float = |at: usize| f32::from_bits(word(at));
        Self {
            wet_dry_mix: float(0),
            reflections_delay: word(4),
            reverb_delay: bytes[8],
            rear_delay: bytes[9],
            side_delay: bytes[10],
            position_left: bytes[11],
            position_right: bytes[12],
            position_matrix_left: bytes[13],
            position_matrix_right: bytes[14],
            early_diffusion: bytes[15],
            late_diffusion: bytes[16],
            low_eq_gain: bytes[17],
            low_eq_cutoff: bytes[18],
            high_eq_gain: bytes[19],
            high_eq_cutoff: bytes[20],
            room_filter_freq: float(21),
            room_filter_main: float(25),
            room_filter_hf: float(29),
            reflections_gain: float(33),
            reverb_gain: float(37),
            decay_time: float(41),
            density: float(45),
            room_size: float(49),
            disable_late_field: word(53) != 0,
        }
    }

    /// Encodes the packed public structure.
    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut bytes = [0; Self::SIZE];
        let mut put = |at: usize, value: u32| {
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(0, self.wet_dry_mix.to_bits());
        put(4, self.reflections_delay);
        put(21, self.room_filter_freq.to_bits());
        put(25, self.room_filter_main.to_bits());
        put(29, self.room_filter_hf.to_bits());
        put(33, self.reflections_gain.to_bits());
        put(37, self.reverb_gain.to_bits());
        put(41, self.decay_time.to_bits());
        put(45, self.density.to_bits());
        put(49, self.room_size.to_bits());
        put(53, u32::from(self.disable_late_field));
        bytes[8..21].copy_from_slice(&[
            self.reverb_delay,
            self.rear_delay,
            self.side_delay,
            self.position_left,
            self.position_right,
            self.position_matrix_left,
            self.position_matrix_right,
            self.early_diffusion,
            self.late_diffusion,
            self.low_eq_gain,
            self.low_eq_cutoff,
            self.high_eq_gain,
            self.high_eq_cutoff,
        ]);
        bytes
    }

    /// Checks the documented ranges.
    pub fn validate(&self) -> Result<(), Error> {
        let bytes = [
            (self.reverb_delay, MAX_REVERB_DELAY),
            (self.rear_delay, MAX_REAR_DELAY),
            (self.side_delay, 5),
            (self.position_left, 30),
            (self.position_right, 30),
            (self.position_matrix_left, 30),
            (self.position_matrix_right, 30),
            (self.early_diffusion, 15),
            (self.late_diffusion, 15),
            (self.low_eq_gain, 12),
            (self.low_eq_cutoff, 9),
            (self.high_eq_gain, 8),
            (self.high_eq_cutoff, 14),
        ];
        let floats = [
            (self.wet_dry_mix, 0.0, 100.0),
            (self.room_filter_freq, 20.0, 20_000.0),
            (self.room_filter_main, -100.0, 0.0),
            (self.room_filter_hf, -100.0, 0.0),
            (self.reflections_gain, -100.0, 20.0),
            (self.reverb_gain, -100.0, 20.0),
            (self.decay_time, 0.1, f32::MAX),
            (self.density, 0.0, 100.0),
            (self.room_size, 1.0, 100.0),
        ];
        if self.reflections_delay > MAX_REFLECTIONS_DELAY
            || bytes.iter().any(|(value, largest)| value > largest)
            || floats
                .iter()
                .any(|(value, low, high)| !(*low..=*high).contains(value))
        {
            return Err(Error::InvalidArg("a reverb parameter is out of range"));
        }
        Ok(())
    }
}

/// Whether the built-in reverb maps this channel layout.
pub(crate) fn supports(inputs: u32, outputs: u32) -> bool {
    matches!((inputs, outputs), (1, 1) | (1, 6) | (2, 2) | (2, 6))
}

/// Whether the built-in reverb runs at this processing rate.
pub(crate) fn supports_rate(rate: u32) -> bool {
    (XAUDIO2FX_REVERB_MIN_FRAMERATE..=XAUDIO2FX_REVERB_MAX_FRAMERATE).contains(&rate)
}

/// A delay length in samples for a documented time parameter. The public
/// documentation scales these with the processing rate: a setting of 300 ms
/// is 300 ms at 48 kHz and 150 ms at 24 kHz.
fn parameter_samples(milliseconds: f64, rate: u32) -> usize {
    let rate = f64::from(rate);
    (milliseconds * rate / REFERENCE_RATE * rate / 1000.0).round() as usize
}

fn network_samples(milliseconds: f64, rate: u32) -> usize {
    ((milliseconds * f64::from(rate) / 1000.0).round() as usize).max(1)
}

fn flush(value: f32) -> f32 {
    if value.abs() < SILENCE { 0.0 } else { value }
}

fn decibels(value: f32) -> f32 {
    10.0f32.powf(value / 20.0)
}

/// The coefficient of a one-pole low-pass section with this corner.
fn pole(frequency: f64, rate: f64) -> f32 {
    (1.0 - (-core::f64::consts::TAU * frequency / rate).exp()) as f32
}

#[derive(Debug, Clone)]
struct Line {
    samples: Vec<f32>,
    next: usize,
}

impl Line {
    fn new(length: usize) -> Self {
        Self {
            samples: vec![0.0; length.max(1)],
            next: 0,
        }
    }

    /// The sample pushed `age` pushes ago; one is the latest.
    fn read(&self, age: usize) -> f32 {
        let length = self.samples.len();
        self.samples[(self.next + length - age) % length]
    }

    /// Stores one sample and reports whether it carries signal.
    fn push(&mut self, value: f32) -> bool {
        self.samples[self.next] = value;
        self.next = (self.next + 1) % self.samples.len();
        value != 0.0
    }
}

/// One all-pass section, which passes its input through at a zero coefficient.
fn all_pass(line: &mut Line, gain: f32, input: f32, loud: &mut bool) -> f32 {
    let delayed = line.read(line.samples.len());
    let stored = flush(input + gain * delayed);
    *loud |= line.push(stored);
    if gain == 0.0 {
        input
    } else {
        delayed - gain * stored
    }
}

#[derive(Debug, Clone)]
struct Comb {
    line: Line,
    /// The delay for the largest room, in samples.
    length: usize,
    low: f32,
    high: f32,
}

#[derive(Debug, Clone)]
struct Wet {
    input: usize,
    output: usize,
    rear: bool,
    early: [Line; 2],
    combs: [Comb; 4],
    late: [Line; 2],
}

#[derive(Debug, Clone)]
struct Room {
    low: f32,
    delay: Line,
}

/// The loop gains of one comb: the gain at 1 kHz and the shelf factors that
/// shorten or lengthen the decay below and above the two equalizer corners.
#[derive(Clone, Copy, Default)]
struct Loop {
    delay: usize,
    gain: f32,
    low: f32,
    high: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct Reverb {
    rate: u32,
    inputs: usize,
    outputs: usize,
    rooms: Vec<Room>,
    wets: Vec<Wet>,
    /// Consecutive frames in which nothing but silence entered any line.
    quiet: usize,
    longest: usize,
}

impl Reverb {
    /// Allocates the network of one layout at one processing rate.
    pub fn new(rate: u32, inputs: usize, outputs: usize) -> Self {
        // Each part is rounded on its own, as the taps are.
        let delay = parameter_samples(f64::from(MAX_REFLECTIONS_DELAY), rate)
            + parameter_samples(f64::from(MAX_REVERB_DELAY), rate)
            + parameter_samples(f64::from(MAX_REAR_DELAY), rate)
            + 1;
        let rooms = vec![
            Room {
                low: 0.0,
                delay: Line::new(delay),
            };
            inputs
        ];
        // Front pair, then the rear pair of 5.1. The center and the low
        // frequency channels of 5.1 stay silent.
        let layout: &[(usize, bool)] = match outputs {
            1 => &[(0, false)],
            2 => &[(0, false), (1, false)],
            _ => &[(0, false), (1, false), (4, true), (5, true)],
        };
        let wets: Vec<Wet> = layout
            .iter()
            .enumerate()
            .map(|(index, &(output, rear))| {
                let all_passes = |times: [f64; 2]| {
                    times.map(|time| {
                        Line::new(network_samples(
                            time + ALLPASS_SPREAD_MS * index as f64,
                            rate,
                        ))
                    })
                };
                Wet {
                    input: (index % 2).min(inputs - 1),
                    output,
                    rear,
                    early: all_passes(EARLY_ALLPASS_MS),
                    combs: COMB_MS.map(|time| {
                        let length = network_samples(time + COMB_SPREAD_MS * index as f64, rate);
                        Comb {
                            line: Line::new(length),
                            length,
                            low: 0.0,
                            high: 0.0,
                        }
                    }),
                    late: all_passes(LATE_ALLPASS_MS),
                }
            })
            .collect();
        let longest = wets
            .iter()
            .flat_map(|wet| wet.combs.iter().map(|comb| comb.length))
            .fold(delay, usize::max);
        Self {
            rate,
            inputs,
            outputs,
            rooms,
            wets,
            quiet: longest,
            longest,
        }
    }

    /// Whether this network was built for the given format.
    pub fn matches(&self, rate: u32, inputs: usize, outputs: usize) -> bool {
        self.rate == rate && self.inputs == inputs && self.outputs == outputs
    }

    /// Whether silent input could still produce output.
    pub fn is_ringing(&self) -> bool {
        self.quiet < self.longest
    }

    fn loops(&self, parameters: &ReverbParameters, wet: &Wet) -> [Loop; 4] {
        let rate = f64::from(self.rate);
        let size = 0.2 + 0.8 * f64::from(parameters.room_size) / 100.0;
        // The decay time is documented as relative to 48 kHz, like the delays.
        let decay = f64::from(parameters.decay_time) * rate / REFERENCE_RATE;
        let low = 10.0f64.powf((f64::from(parameters.low_eq_gain) - 8.0) / 20.0);
        let high = 10.0f64.powf((f64::from(parameters.high_eq_gain) - 8.0) / 20.0);
        core::array::from_fn(|index| {
            let delay = ((wet.combs[index].length as f64 * size).round() as usize).max(1);
            // A loop that loses 60 dB over the decay time.
            let gain = |time: f64| {
                10.0f64
                    .powf(-3.0 * delay as f64 / rate / time)
                    .min(MAX_FEEDBACK)
            };
            let middle = gain(decay);
            Loop {
                delay,
                gain: middle as f32,
                low: (gain(decay * low) / middle) as f32,
                high: (gain(decay * high) / middle) as f32,
            }
        })
    }

    /// Processes interleaved input frames into interleaved output frames.
    pub fn process(
        &mut self,
        parameters: &ReverbParameters,
        input: &[f64],
    ) -> Result<Vec<f64>, Error> {
        let rate = self.rate;
        let mix = parameters.wet_dry_mix / 100.0;
        let reflections = parameter_samples(f64::from(parameters.reflections_delay), rate);
        let reverb = parameter_samples(f64::from(parameters.reverb_delay), rate);
        let rear = parameter_samples(f64::from(parameters.rear_delay), rate);
        // The room corner is documented as relative to 48 kHz.
        let room_pole = pole(f64::from(parameters.room_filter_freq), REFERENCE_RATE);
        let room_gain = decibels(parameters.room_filter_main);
        let room_high = decibels(parameters.room_filter_hf);
        let low_pole = pole(
            50.0 * f64::from(parameters.low_eq_cutoff + 1),
            f64::from(rate),
        );
        let high_pole = pole(
            1000.0 + 500.0 * f64::from(parameters.high_eq_cutoff),
            f64::from(rate),
        );
        let early_diffusion = MAX_DIFFUSION * f32::from(parameters.early_diffusion) / 15.0;
        let late_diffusion = MAX_DIFFUSION * f32::from(parameters.late_diffusion) / 15.0;
        let reflections_gain = decibels(parameters.reflections_gain);
        let reverb_gain = decibels(parameters.reverb_gain);
        // A lower density leaves one comb dominant, which sounds hollow.
        let density = parameters.density / 100.0;
        let weights = [1.0, density, density, density];
        let total: f32 = weights.iter().sum();
        let loops: Vec<[Loop; 4]> = self
            .wets
            .iter()
            .map(|wet| self.loops(parameters, wet))
            .collect();

        let frames = input.len() / self.inputs;
        let mut output = vec![0.0; frames * self.outputs];
        for (frame, out) in input
            .chunks_exact(self.inputs)
            .zip(output.chunks_exact_mut(self.outputs))
        {
            let mut loud = false;
            let mut dry = [0.0f32; 2];
            for ((room, sample), dry) in self.rooms.iter_mut().zip(frame).zip(&mut dry) {
                *dry = narrow(*sample)?;
                room.low = flush(room_pole * *dry + (1.0 - room_pole) * room.low);
                let shaped = room_gain * (*dry + (room_high - 1.0) * (*dry - room.low));
                loud |= room.delay.push(flush(shaped)) | (room.low != 0.0);
            }
            for (wet, loops) in self.wets.iter_mut().zip(&loops) {
                let offset = if wet.rear { rear } else { 0 };
                let delay = &self.rooms[wet.input].delay;
                let mut early = delay.read(reflections + offset + 1);
                let arrival = delay.read(reflections + reverb + offset + 1);
                for line in &mut wet.early {
                    early = all_pass(line, early_diffusion, early, &mut loud);
                }
                let mut late = 0.0;
                for ((comb, settings), weight) in wet.combs.iter_mut().zip(loops).zip(weights) {
                    let sample = if parameters.disable_late_field {
                        comb.low = 0.0;
                        comb.high = 0.0;
                        0.0
                    } else {
                        let mut echo = comb.line.read(settings.delay);
                        comb.low = flush(low_pole * echo + (1.0 - low_pole) * comb.low);
                        echo += (settings.low - 1.0) * comb.low;
                        comb.high = flush(high_pole * echo + (1.0 - high_pole) * comb.high);
                        echo += (settings.high - 1.0) * (echo - comb.high);
                        flush(arrival + settings.gain * echo)
                    };
                    loud |= comb.line.push(sample) | (comb.low != 0.0) | (comb.high != 0.0);
                    late += weight * sample;
                }
                late /= total;
                for line in &mut wet.late {
                    late = all_pass(line, late_diffusion, late, &mut loud);
                }
                if parameters.disable_late_field {
                    late = 0.0;
                }
                // The rear outputs of 5.1 carry no direct signal.
                let direct = if wet.rear { 0.0 } else { dry[wet.input] };
                let value =
                    direct * (1.0 - mix) + (reflections_gain * early + reverb_gain * late) * mix;
                if !value.is_finite() {
                    return Err(Error::InvalidArg("the reverb exceeds finite samples"));
                }
                out[wet.output] = f64::from(value);
            }
            self.quiet = if loud {
                0
            } else {
                self.quiet.saturating_add(1)
            };
        }
        Ok(output)
    }
}
