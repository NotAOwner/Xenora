// SPDX-License-Identifier: GPL-3.0-or-later

//! A small synthetic host for the filter and effect tests: float samples in an
//! address range, voices that play them and the rendered left channel.

#![allow(dead_code)] // Each test binary uses its own part.

use xenora_xaudio2::{BufferDesc, EngineId, Error, Runtime, VoiceId, WaveFormat};

pub const BASE: u64 = 0x1000;
pub const RATE: u32 = 48_000;

pub fn float32(channels: u16, rate: u32) -> WaveFormat {
    let align = channels * 4;
    let mut bytes = Vec::new();
    for field in [3u16, channels] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * u32::from(align)).to_le_bytes());
    for field in [align, 32, 0] {
        bytes.extend(field.to_le_bytes());
    }
    WaveFormat::parse(&bytes).unwrap()
}

/// Guest-like audio memory starting at `BASE`.
#[derive(Default)]
pub struct Samples(pub Vec<u8>);

impl Samples {
    /// Appends samples and describes them as one buffer.
    pub fn buffer(&mut self, samples: &[f32], flags: u32, loops: u32) -> BufferDesc {
        let address = BASE + self.0.len() as u64;
        self.0
            .extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
        BufferDesc {
            flags,
            audio_bytes: (samples.len() * 4) as u32,
            audio_data: address,
            play_begin: 0,
            play_length: 0,
            loop_begin: 0,
            loop_length: 0,
            loop_count: loops,
            context: address,
        }
    }

    pub fn read(&self, address: u64, output: &mut [u8]) -> Result<(), Error> {
        let start = (address - BASE) as usize;
        output.copy_from_slice(
            self.0
                .get(start..start + output.len())
                .ok_or(Error::Pointer("outside the samples"))?,
        );
        Ok(())
    }
}

pub fn engine(master_channels: u32) -> (Runtime, EngineId) {
    let mut rt = Runtime::new();
    let engine = rt.create_engine(0, 1).unwrap();
    rt.create_mastering_voice(engine, master_channels, RATE, 0, 0, 0, 6)
        .unwrap();
    (rt, engine)
}

/// A mono float source with one queued buffer.
pub fn source(
    rt: &mut Runtime,
    engine: EngineId,
    flags: u32,
    memory: &mut Samples,
    samples: &[f32],
    loops: u32,
) -> VoiceId {
    let voice = rt
        .create_source_voice(engine, &float32(1, RATE), flags, 2.0, 0, 0, 0)
        .unwrap();
    let buffer = memory.buffer(samples, 0, loops);
    rt.submit_source_buffer(voice, &buffer, 0).unwrap();
    voice
}

/// Renders whole quanta and returns the left channel of the stereo device.
pub fn render(rt: &mut Runtime, engine: EngineId, memory: &Samples, frames: usize) -> Vec<f64> {
    let mut left = Vec::with_capacity(frames);
    while left.len() < frames {
        let step = (frames - left.len()).min(480);
        let (pcm, _) = rt
            .render_engine_unclipped(engine, step, |address, output| memory.read(address, output))
            .unwrap();
        left.extend(pcm.as_chunks::<2>().0.iter().map(|frame| frame[0]));
    }
    left
}

/// A sine with the given amplitude, starting at phase zero.
pub fn sine(frequency: f64, amplitude: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|n| {
            (amplitude * (core::f64::consts::TAU * frequency * n as f64 / f64::from(RATE)).sin())
                as f32
        })
        .collect()
}
