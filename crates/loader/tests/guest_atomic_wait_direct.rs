// SPDX-License-Identifier: GPL-3.0-or-later

//! Original C guests exercising the Microsoft STL atomic-wait satellite
//! (`msvcp140_atomic_wait.dll`) through the shared scheduler-backed address
//! queue. The five exports forward to the Win32 waits in the public STL
//! implementation, so the witness pairs both families in one binary.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use xenora_loader::Clock;
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::ImportRegistry;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup, run_synthetic_startup_scheduled,
    run_synthetic_startup_scheduled_parallel,
};

const SATELLITE: &str = "msvcp140_atomic_wait.dll";
const LAYOUT: StartupLayout = StartupLayout {
    image_base: 0x1_4000_0000,
    stack_top: 0x2_0001_0000,
    tls_base: 0x3_0000_0000,
};

const SATELLITE_IMPORTS: [&str; 5] = [
    "__std_atomic_wait_direct",
    "__std_atomic_notify_one_direct",
    "__std_atomic_notify_all_direct",
    "__std_execution_wait_on_uchar",
    "__std_execution_wake_by_address_all",
];

fn fixture(name: &str) -> Vec<u8> {
    static OUTPUT: OnceLock<PathBuf> = OnceLock::new();
    let output = OUTPUT.get_or_init(|| {
        let output = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("atomic-wait-direct-{}", std::process::id()));
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/compat_fixtures/build-atomic-wait-direct.sh");
        let build = Command::new("sh")
            .arg(script)
            .arg(&output)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        output
    });
    std::fs::read(output.join(name)).unwrap()
}

fn run(bytes: &[u8], quantum: usize, parallel_workers: Option<usize>) -> (ExitReason, u64, usize) {
    let clock = Arc::new(MockClock::new(0));
    let state = Arc::new(ServicesState::new(clock.clone()));
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let result = if let Some(workers) = parallel_workers {
        run_synthetic_startup_scheduled_parallel(
            bytes,
            LAYOUT,
            imports,
            Arc::clone(&state),
            2_000_000,
            quantum,
            workers,
            |_| {},
        )
    } else {
        run_synthetic_startup_scheduled(
            bytes,
            LAYOUT,
            imports,
            Arc::clone(&state),
            2_000_000,
            quantum,
            |_| {},
        )
    }
    .expect("start the atomic-wait satellite guest");
    (
        result.execution.exit_reason,
        clock.performance_count(),
        state.open_handle_count(),
    )
}

#[test]
fn compiled_guest_mixes_win32_and_stl_address_waits() {
    let bytes = fixture("atomic-wait-direct.exe");
    let report = probe_pe_bytes(&bytes, &ProbeConfig::default()).unwrap();
    assert_eq!(report.import_error, None);
    for name in SATELLITE_IMPORTS {
        let modules: Vec<_> = report
            .imports
            .iter()
            .filter(|entry| entry.symbol == name)
            .map(|entry| entry.dll.as_str())
            .collect();
        assert_eq!(modules, [SATELLITE], "{name}");
    }
    for quantum in [1, 64, 1024] {
        // Five 1 ms waiter starts, one 1 ms unrelated-address control settle
        // and one 1 ms timeout wait: 7 ms at 10,000 clock units each.
        assert_eq!(
            run(&bytes, quantum, None),
            (ExitReason::ProcessExit(0), 70_000, 0),
            "quantum {quantum}"
        );
    }
    for workers in [2, 4] {
        let (exit, _elapsed, handles) = run(&bytes, 64, Some(workers));
        assert_eq!(
            (exit, handles),
            (ExitReason::ProcessExit(0), 0),
            "parallel workers {workers}"
        );
    }
}

#[test]
fn a_blocking_satellite_wait_without_a_scheduler_is_refused() {
    let bytes = fixture("atomic-wait-direct-unscheduled.exe");
    let clock = Arc::new(MockClock::new(0));
    let state = Arc::new(ServicesState::new(clock.clone()));
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, state);
    let result = run_synthetic_startup(&bytes, LAYOUT, imports, 2_000_000).unwrap();
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(clock.performance_count(), 0);
}
