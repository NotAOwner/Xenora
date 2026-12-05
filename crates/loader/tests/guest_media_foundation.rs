// SPDX-License-Identifier: GPL-3.0-or-later

//! Original PE32+ witness for the Media Foundation mfplat/mfreadwrite subset.
//!
//! The same authored image runs on the ARM64 dynamic binary translator and on
//! the x86-64 interpreter. It stages the original H.264+AAC fixture into the
//! synthetic VFS, opens IMFSourceReader instances by URL and byte stream,
//! verifies decoded video pixels inside the documented bounded H.264
//! tolerance, decodes the AAC audio track to PCM16 with energy conformance,
//! exercises duration, bounded seek, stream selection, media type contracts
//! and the negative URL/stream/shutdown cases.

use std::sync::Arc;
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::{ImportRegistry, ServiceStatus};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup_interpreted_scheduled, run_synthetic_startup_scheduled,
};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-media-foundation.exe");
const INSTRUCTION_LIMIT: usize = 40_000_000;

fn layout() -> StartupLayout {
    StartupLayout {
        image_base: 0x1_4000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    }
}

fn new_state() -> (Arc<ServicesState>, ImportRegistry) {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    (state, registry)
}

#[test]
fn guest_media_foundation_exports_are_registered() {
    use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
    let probe = probe_pe_bytes(GUEST, &ProbeConfig::default()).expect("inspect the original PE");
    for (module, symbol) in [
        ("mfplat.dll", "MFStartup"),
        ("mfplat.dll", "MFCreateFile"),
        ("mfreadwrite.dll", "MFCreateSourceReaderFromURL"),
        ("mfreadwrite.dll", "MFCreateSourceReaderFromByteStream"),
    ] {
        let name = xenora_loader::import_table::ImportName::Name(symbol.to_owned());
        let import = probe
            .imports
            .iter()
            .find(|import| import.dll.eq_ignore_ascii_case(module) && import.import_name == name);
        if let Some(import) = import {
            assert_eq!(
                import.service_status,
                Some(ServiceStatus::Partial),
                "{module}!{symbol}"
            );
        } else {
            panic!("{module}!{symbol} not imported");
        }
    }
}

#[test]
fn guest_media_foundation_witness_runs_on_the_arm64_dbt() {
    let (state, registry) = new_state();
    let result = run_synthetic_startup_scheduled(
        GUEST,
        layout(),
        registry,
        Arc::clone(&state),
        INSTRUCTION_LIMIT,
        64,
        |_| {},
    )
    .expect("start the Media Foundation witness");
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    assert_eq!(state.open_handle_count(), 0);
    assert!(result.dbt_metrics.dbt_dispatches > 0);
}

#[test]
fn guest_media_foundation_witness_runs_on_the_interpreter() {
    let (state, registry) = new_state();
    let result = run_synthetic_startup_interpreted_scheduled(
        GUEST,
        layout(),
        registry,
        Arc::clone(&state),
        INSTRUCTION_LIMIT,
        64,
        |_| {},
    )
    .expect("start the Media Foundation witness");
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    assert_eq!(state.open_handle_count(), 0);
}
