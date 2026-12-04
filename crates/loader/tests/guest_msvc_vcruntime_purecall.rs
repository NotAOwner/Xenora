// SPDX-License-Identifier: GPL-3.0-or-later
//! Original compiler-driven VCRUNTIME pure-virtual dispatch witnesses.
//! Run `cargo test --locked -p xenora-loader --test
//! guest_msvc_vcruntime_purecall` on native Apple Silicon.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};
use xenora_loader::{ExitReason, ImportRegistry};

fn directory() -> &'static Path {
    static OUTPUT: OnceLock<PathBuf> = OnceLock::new();
    OUTPUT.get_or_init(|| {
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("msvc-purecall-{}", std::process::id()));
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/pe/msvc-vcruntime-purecall/build.sh");
        let build = Command::new("sh")
            .arg(&script)
            .arg(&directory)
            .output()
            .expect("run the purecall witness builder");
        assert!(
            build.status.success(),
            "{} failed:\n{}{}",
            script.display(),
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        directory
    })
}

fn run(name: &str, expected: u32) {
    let bytes = fs::read(directory().join(name)).expect("read purecall witness");
    let probe = probe_pe_bytes(&bytes, &ProbeConfig::default()).unwrap();
    assert_eq!(probe.import_error, None);
    assert!(
        probe
            .imports
            .iter()
            .any(|import| import.dll == "vcruntime140.dll" && import.symbol == "_purecall"),
        "{name}: missing compiler-emitted vcruntime140.dll!_purecall"
    );
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    let result = run_synthetic_startup(
        &bytes,
        StartupLayout {
            image_base: 0x1_4000_0000,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        },
        registry,
        1_000_000,
    )
    .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert_eq!(
        result.execution.exit_reason,
        ExitReason::ProcessExit(expected),
        "{name}"
    );
    if expected == 42 {
        assert_eq!(state.exit_status(), Some(42));
    }
}

#[test]
fn compiler_pure_virtual_dispatch_honors_default_returning_exit_and_cleared_handlers() {
    run("purecall-default.exe", 3);
    run("purecall-returning.exe", 3);
    run("purecall-explicit_exit.exe", 42);
    run("purecall-cleared.exe", 3);
}
