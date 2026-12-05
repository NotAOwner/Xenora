// SPDX-License-Identifier: GPL-3.0-or-later

//! Voice filters, a send filter and the two built-in effects driven by a guest
//! PE, under the interpreter and under the ARM64 translator.
//!
//! The program is `fixtures/pe/xaudio2-effects/entry.c`, built by the script
//! next to it. Its exit code is the line of the first check that failed. The
//! rendered audio is compared here: against values derived from the
//! documented filter recurrence, and bit for bit between the two engines.

use std::sync::Arc;
use xenora_loader::cpu::{CpuState, ExitReason, Interpreter};
use xenora_loader::imports::{ENTRY_RETURN, ImportRegistry, RETURN_SENTINEL_PAGE};
use xenora_loader::memory::MemoryPermissions;
use xenora_loader::pe::ParsedPe;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};

const PE: &[u8] = include_bytes!("../../../fixtures/pe/xaudio2-effects/xaudio2-effects.exe");
/// The interleaved stereo samples of one 480-frame quantum.
const QUANTUM: usize = 480 * 2;
/// The number of quanta the program renders.
const QUANTA: usize = 16;

fn services() -> (Arc<ServicesState>, ImportRegistry) {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    (state, registry)
}

fn run_translated() -> Vec<f32> {
    let (state, registry) = services();
    let layout = StartupLayout {
        image_base: 0x2_5000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let run = run_synthetic_startup(PE, layout, registry, 20_000_000).unwrap();
    assert!(
        run.dbt_metrics.instructions_executed > 0,
        "the translator must have run guest instructions"
    );
    finish(&state, run.execution.exit_reason)
}

fn run_interpreted() -> Vec<f32> {
    const STACK_TOP: u64 = 0x2_0001_0000;
    const STACK_SIZE: u64 = 0x1_0000;
    const TEB: u64 = 0x3_0001_0000;
    let (state, mut registry) = services();
    let pe = ParsedPe::parse(PE).unwrap();
    let mut image = pe.load_into_memory(PE).unwrap();
    let entry = image.entry_point;
    let memory = &mut image.memory;
    memory
        .map_region(
            STACK_TOP - STACK_SIZE,
            STACK_SIZE as usize,
            MemoryPermissions::READ_WRITE,
        )
        .unwrap();
    memory
        .map_region(TEB, 0x2000, MemoryPermissions::READ_WRITE)
        .unwrap();
    // The stack bounds and the self pointer of the Win64 thread block.
    memory.write_u64(TEB + 0x08, STACK_TOP).unwrap();
    memory
        .write_u64(TEB + 0x10, STACK_TOP - STACK_SIZE)
        .unwrap();
    memory.write_u64(TEB + 0x30, TEB).unwrap();
    registry
        .bind_imports(&pe, PE, pe.image_base, memory)
        .unwrap();
    memory
        .map_region(RETURN_SENTINEL_PAGE, 0x1000, MemoryPermissions::NO_ACCESS)
        .unwrap();
    memory.write_u64(STACK_TOP - 40, ENTRY_RETURN).unwrap();
    let mut cpu = CpuState::new(entry, STACK_TOP - 40);
    cpu.gs_base = TEB;
    let mut interpreter = Interpreter::new(cpu, memory, usize::MAX);
    let mut steps = 0u64;
    let reason = loop {
        steps += 1;
        assert!(steps < 20_000_000, "the guest did not exit");
        let rip = interpreter.cpu.rip;
        if registry.is_service_trampoline(rip) {
            if let Err(reason) = registry.dispatch(rip, &mut interpreter.cpu, interpreter.memory) {
                break reason;
            }
        } else {
            match interpreter.step() {
                Ok(None) => {}
                Ok(Some(reason)) | Err(reason) => break reason,
            }
        }
    };
    finish(&state, reason)
}

/// Checks that the program passed and left nothing behind, and takes its audio.
fn finish(state: &ServicesState, reason: ExitReason) -> Vec<f32> {
    let ExitReason::ProcessExit(line) = reason else {
        panic!("the acceptance program did not exit: {reason:?}");
    };
    assert_eq!(line, 0, "the check at entry.c line {line} failed");
    let diagnostics = state.xaudio2_diagnostics();
    assert_eq!(diagnostics.engines, 0);
    assert_eq!(diagnostics.mastering_voices, 0);
    assert_eq!(diagnostics.source_voices, 0);
    assert_eq!(diagnostics.submix_voices, 0);
    assert_eq!(diagnostics.effects, 0);
    assert_eq!(diagnostics.queued_buffers, 0);
    let audio = state.guest_audio_diagnostics();
    assert_eq!(audio.failures, 0);
    assert_eq!(audio.capture_dropped_frames, 0);
    state.take_guest_audio_samples()
}

/// One quantum of the capture, numbered from one as in the guest program.
fn quantum(audio: &[f32], number: usize) -> &[f32] {
    &audio[(number - 1) * QUANTUM..number * QUANTUM]
}

fn channel_rms(samples: &[f32], channel: usize) -> f64 {
    let squares: f64 = samples
        .iter()
        .skip(channel)
        .step_by(2)
        .map(|&sample| f64::from(sample) * f64::from(sample))
        .sum();
    (squares / (samples.len() / 2) as f64).sqrt()
}

/// The RMS level of the filtered 12 kHz tone. At z = j the documented
/// recurrence has the denominator F + j(2 - F*F - F) when OneOverQ is one.
fn filtered_rms(numerator: impl Fn(f64) -> f64) -> f64 {
    let f = f64::from(0.130_806_26_f32);
    let magnitude = numerator(f) / f.hypot(2.0 - f * f - f);
    0.5 * magnitude / core::f64::consts::SQRT_2
}

fn check_audio(audio: &[f32]) {
    assert_eq!(audio.len(), QUANTA * QUANTUM);
    let tone: Vec<f32> = (0..480)
        .flat_map(|frame| {
            let sample = [0.0, 0.5, 0.0, -0.5][frame % 4];
            [sample, sample]
        })
        .collect();
    // Unfiltered, back to bypass, and through a disabled meter.
    for number in [1, 6, 7] {
        assert_eq!(quantum(audio, number), tone, "quantum {number}");
    }
    let low = filtered_rms(|f| f * f);
    let high = filtered_rms(|_| 2.0);
    // The voice low-pass, the voice high-pass and the send low-pass.
    for (number, expected) in [(3, low), (5, high), (9, low)] {
        for channel in 0..2 {
            let measured = channel_rms(quantum(audio, number), channel);
            assert!(
                (measured - expected).abs() < 1e-6,
                "quantum {number} channel {channel}: {measured} is not {expected}"
            );
        }
    }
    // A wet-only reverb is silent until its first reflection, 5 ms in.
    let first = quantum(audio, 10);
    assert!(first[..240 * 2].iter().all(|&sample| sample == 0.0));
    for number in [10, 11, 12] {
        assert!(
            quantum(audio, number).iter().any(|&sample| sample != 0.0),
            "quantum {number} is silent"
        );
    }
    // The plain stop discarded the tail and the reverb state.
    assert!(quantum(audio, 13).iter().all(|&sample| sample == 0.0));
    // The same burst repeats exactly, and a tail kept by XAUDIO2_PLAY_TAILS
    // is the tail of a voice that was left running.
    for (repeat, original) in [(14, 10), (15, 11), (16, 12)] {
        assert_eq!(quantum(audio, repeat), quantum(audio, original));
    }
}

#[test]
fn guest_effects_render_identically_under_both_engines() {
    let report = probe_pe_bytes(PE, &ProbeConfig::default()).unwrap();
    assert_eq!(report.import_error, None);
    for symbol in [
        "XAudio2Create",
        "CreateAudioVolumeMeter",
        "CreateAudioReverb",
    ] {
        assert!(
            report
                .imports
                .iter()
                .any(|import| import.dll == "xaudio2_9.dll" && import.symbol == symbol),
            "{symbol}"
        );
    }
    let translated = run_translated();
    let interpreted = run_interpreted();
    check_audio(&translated);
    let bits = |audio: &[f32]| audio.iter().map(|s| s.to_bits()).collect::<Vec<_>>();
    assert_eq!(bits(&translated), bits(&interpreted));
}
