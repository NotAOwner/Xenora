// SPDX-License-Identifier: GPL-3.0-or-later

//! Original Win64 NLS witness; its exit code is the source line of the first
//! failed check. The same PE image runs through each CPU engine and scheduler.
use std::sync::Arc;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup_interpreted_scheduled, run_synthetic_startup_scheduled,
};
use xenora_loader::{
    ExitReason, ImportRegistry, MockClock, ServicesState, register_standard_services,
};

const PE: &[u8] = include_bytes!("../../../fixtures/pe/nls-unicode-idna/nls-unicode-idna.exe");
const BUDGET: usize = 2_000_000;
// 2024-02-29 13:04:05 UTC, safely inside both named DST rules' year range.
const FILETIME: u64 = 133_536_854_450_000_000;

#[test]
fn original_guest_exercises_nls_on_both_cpu_engines() {
    let probe = probe_pe_bytes(PE, &ProbeConfig::default()).unwrap();
    assert_eq!(probe.import_error, None);
    for symbol in [
        "NormalizeString",
        "IsNormalizedString",
        "IdnToAscii",
        "IdnToUnicode",
        "IdnToNameprepUnicode",
    ] {
        assert!(
            probe
                .imports
                .iter()
                .any(|entry| entry.dll == "normaliz.dll" && entry.symbol == symbol),
            "missing normaliz.dll!{symbol}"
        );
    }
    for symbol in [
        "CompareStringEx",
        "LCMapStringEx",
        "GetLocaleInfoEx",
        "GetNumberFormatEx",
        "GetCurrencyFormatEx",
        "GetDateFormatEx",
        "EnumDynamicTimeZoneInformation",
        "GetTimeZoneInformationForYear",
        "SystemTimeToTzSpecificLocalTimeEx",
        "TzSpecificLocalTimeToSystemTimeEx",
    ] {
        assert!(
            probe
                .imports
                .iter()
                .any(|entry| entry.dll == "kernel32.dll" && entry.symbol == symbol),
            "missing kernel32.dll!{symbol}"
        );
    }
    for (interpreted, quantum) in [(false, 1), (false, 64), (true, 1), (true, 64)] {
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(FILETIME))));
        let mut registry = ImportRegistry::new();
        register_standard_services(&mut registry, Arc::clone(&state));
        let layout = StartupLayout {
            image_base: 0x1_4000_0000,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        };
        let start = if interpreted {
            run_synthetic_startup_interpreted_scheduled
        } else {
            run_synthetic_startup_scheduled
        };
        let result = start(
            PE,
            layout,
            registry,
            Arc::clone(&state),
            BUDGET,
            quantum,
            |_| {},
        )
        .unwrap_or_else(|err| panic!("interpreter={interpreted}, quantum={quantum}: {err:#}"));
        assert_eq!(
            (result.execution.exit_reason, state.exit_status()),
            (ExitReason::ProcessExit(0), Some(0)),
            "interpreter={interpreted}, quantum={quantum}: exit code is the failed guest source line"
        );
        assert_eq!(result.dbt_metrics.native_bytes_emitted > 0, !interpreted);
    }
}
