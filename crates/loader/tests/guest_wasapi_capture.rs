// SPDX-License-Identifier: GPL-3.0-or-later

//! Event-driven WASAPI render, render loopback, synthetic capture and the
//! stream clock driven by a guest PE, under the interpreter and under the ARM64
//! translator.
//!
//! The program is `fixtures/pe/wasapi-capture/entry.c`, built by the script
//! next to it. Its exit code is the line of the first check that failed. The
//! guest compares the captured packets bit for bit with what it rendered; the
//! test compares the device output of both engines.

use std::sync::Arc;
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::ImportRegistry;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, StartupResult, run_synthetic_startup_interpreted_scheduled,
    run_synthetic_startup_scheduled,
};

const PE: &[u8] = include_bytes!("../../../fixtures/pe/wasapi-capture/wasapi-capture.exe");
/// The interleaved stereo samples of one 10 ms period.
const PERIOD: usize = 480 * 2;
const BUDGET: usize = 2_000_000;

type Run = fn(
    &[u8],
    StartupLayout,
    ImportRegistry,
    Arc<ServicesState>,
    usize,
    usize,
    fn(xenora_loader::startup::StartupEvent),
) -> Result<StartupResult, Box<dyn std::error::Error>>;

fn run(engine: Run) -> (StartupResult, Vec<f32>) {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    let layout = StartupLayout {
        image_base: 0x1_5000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let result = engine(PE, layout, registry, Arc::clone(&state), BUDGET, 64, |_| {})
        .expect("start the authored WASAPI capture fixture");
    let ExitReason::ProcessExit(line) = result.execution.exit_reason else {
        panic!(
            "the acceptance program did not exit: {:?}",
            result.execution.exit_reason
        );
    };
    assert_eq!(line, 0, "the check at entry.c line {line} failed");
    assert!(!state.has_started_wasapi());
    let diagnostics = state.guest_audio_diagnostics();
    assert_eq!(diagnostics.failures, 0);
    assert_eq!(diagnostics.missed_quanta, 0);
    assert_eq!(diagnostics.capture_dropped_frames, 0);
    (result, state.take_guest_audio_samples())
}

/// The ramp the guest renders, in interleaved device samples.
fn ramp(first: usize, frames: usize) -> impl Iterator<Item = f32> {
    (first..first + frames).flat_map(|frame| {
        let value = (frame + 1) as f32;
        [value / 16384.0, value / -32768.0]
    })
}

/// The twenty-one periods the program lets the device run: ten of ramp, seven
/// of silence while the render stream is stopped, one resumed ramp period, one
/// period of the ramp rendered again after Reset, a short period of 100 frames
/// and one underrun period.
fn expected() -> Vec<f32> {
    ramp(0, 4800)
        .chain(std::iter::repeat_n(0.0, 7 * PERIOD))
        .chain(ramp(4800, 480))
        .chain(ramp(0, 480))
        .chain(ramp(480, 100))
        .chain(std::iter::repeat_n(0.0, 380 * 2 + PERIOD))
        .collect()
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

#[test]
fn guest_events_clock_and_capture_agree_under_both_engines() {
    let report = probe_pe_bytes(PE, &ProbeConfig::default()).unwrap();
    assert_eq!(report.import_error, None);

    let (translated, translated_audio) = run(run_synthetic_startup_scheduled);
    assert!(
        translated.dbt_metrics.instructions_executed > 0,
        "the translator must have run guest instructions"
    );
    let (interpreted, interpreted_audio) = run(run_synthetic_startup_interpreted_scheduled);
    assert_eq!(
        interpreted.dbt_metrics.instructions_executed, 0,
        "the second run must be interpreted"
    );

    assert_eq!(bits(&translated_audio), bits(&expected()));
    assert_eq!(bits(&interpreted_audio), bits(&translated_audio));
}
