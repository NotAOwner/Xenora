// SPDX-License-Identifier: GPL-3.0-or-later

//! The original Unicode USER32 witness runs through the ARM64 DBT and the
//! x86-64 interpreter. The guest checks the C++ `this`-during-create pattern,
//! per-window private data, geometry and monitor queries, same-thread
//! SendMessage, a blocking GetMessage loop with two timers, and the documented
//! negative cases. A failed check exits with its source line, so exit code 0
//! is the witness.

use std::sync::Arc;
use xenora_loader::cpu::{CpuState, ExitReason};
use xenora_loader::imports::{ENTRY_RETURN, ImportRegistry};
use xenora_loader::memory::{GuestMemory, MemoryPermissions};
use xenora_loader::pe::ParsedPe;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::scheduler::{Outcome, Scheduler};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup_scheduled};

const PE: &[u8] =
    include_bytes!("../../../fixtures/pe/user32-unicode-state/user32-unicode-state.exe");
const BUDGET: usize = 2_000_000;

fn layout() -> StartupLayout {
    StartupLayout {
        image_base: 0x1_5000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    }
}

#[test]
fn guest_uses_the_exact_unicode_user32_imports() {
    let report = probe_pe_bytes(PE, &ProbeConfig::default()).unwrap();
    assert_eq!(report.import_error, None);
    for symbol in [
        "RegisterClassExW",
        "UnregisterClassW",
        "CreateWindowExW",
        "DefWindowProcW",
        "GetMessageA",
        "GetMessageW",
        "PeekMessageW",
        "TranslateMessage",
        "DispatchMessageW",
        "SendMessageW",
        "PostQuitMessage",
        "SetWindowLongPtrW",
        "GetWindowLongPtrW",
        "SetWindowLongW",
        "GetWindowLongW",
        "GetClientRect",
        "GetWindowRect",
        "AdjustWindowRect",
        "AdjustWindowRectEx",
        "MoveWindow",
        "SetWindowPos",
        "GetSystemMetrics",
        "GetDpiForWindow",
        "MonitorFromWindow",
        "GetMonitorInfoW",
        "SetTimer",
        "KillTimer",
        "DestroyWindow",
        "ShowWindow",
        "IsWindowVisible",
    ] {
        let matches: Vec<_> = report
            .imports
            .iter()
            .filter(|entry| entry.symbol == symbol)
            .collect();
        assert_eq!(matches.len(), 1, "{symbol}");
        assert_eq!(matches[0].dll, "user32.dll", "{symbol}");
    }
}

fn instance() -> (Arc<ServicesState>, ImportRegistry) {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    (state, registry)
}

fn assert_shutdown(state: &ServicesState) {
    assert_eq!(state.exit_status(), Some(0));
    assert_eq!(state.open_handle_count(), 0);
}

fn map(memory: &mut GuestMemory, region: std::ops::Range<u64>) {
    memory
        .map_region(
            region.start,
            (region.end - region.start) as usize,
            MemoryPermissions::READ_WRITE,
        )
        .unwrap();
}

/// The same entry context the loader constructs for a TLS-free executable,
/// using the public checked PE mapper.
fn interpreter_fixture(image: &[u8], registry: &mut ImportRegistry) -> (GuestMemory, CpuState) {
    let layout = layout();
    let pe = ParsedPe::parse(image).unwrap();
    assert_eq!(pe.image_base, layout.image_base);
    let mut loaded = pe.load_into_memory(image).unwrap();
    let memory = &mut loaded.memory;
    map(memory, layout.stack_range(Some(image)).unwrap());
    map(memory, layout.tls_array_range().unwrap());
    let teb = layout.teb_range().unwrap();
    let gs_base = teb.start;
    map(memory, teb);
    memory.write_u64(gs_base + 0x30, gs_base).unwrap();
    memory.write_u64(gs_base + 0x58, layout.tls_base).unwrap();
    registry
        .bind_imports(&pe, image, pe.image_base, memory)
        .unwrap();
    let rsp = layout.stack_top - 40;
    memory.write_u64(rsp, ENTRY_RETURN).unwrap();
    let mut cpu = CpuState::new(loaded.entry_point, rsp);
    cpu.gs_base = gs_base;
    (loaded.memory, cpu)
}

#[test]
fn dbt_executes_the_unicode_window_state_witness() {
    for quantum in [1, 64, 1024] {
        let (state, registry) = instance();
        let result = run_synthetic_startup_scheduled(
            PE,
            layout(),
            registry,
            Arc::clone(&state),
            BUDGET,
            quantum,
            |_| {},
        )
        .unwrap();
        assert_eq!(
            result.execution.exit_reason,
            ExitReason::ProcessExit(0),
            "DBT quantum {quantum}"
        );
        assert!(result.dbt_metrics.dbt_dispatches > 0);
        assert_shutdown(&state);
    }
}

#[test]
fn interpreter_executes_the_unicode_window_state_witness() {
    for quantum in [64, 1024] {
        let (state, mut registry) = instance();
        let (mut memory, cpu) = interpreter_fixture(PE, &mut registry);
        let report = Scheduler::new(Arc::clone(&state), quantum)
            .run_interpreter(&registry, &mut memory, &cpu, BUDGET)
            .unwrap();
        assert!(
            matches!(
                report.outcome,
                Outcome::Fault {
                    reason: ExitReason::ProcessExit(0),
                    ..
                }
            ),
            "interpreter quantum {quantum}: {:?}",
            report.outcome
        );
        assert_shutdown(&state);
    }
}

#[test]
fn the_fixture_is_reproducible_from_its_source() {
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("user32-unicode-state-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/pe/user32-unicode-state/build.sh");
    let build = std::process::Command::new("sh")
        .arg(script)
        .arg("--check")
        .current_dir(&out)
        .output()
        .expect("run the fixture build check");
    assert!(
        build.status.success(),
        "{}{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
}
