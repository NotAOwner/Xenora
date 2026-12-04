// SPDX-License-Identifier: GPL-3.0-or-later
//! Original Microsoft x64 VCRUNTIME exception-message record witnesses.
//! Run `cargo test --locked -p xenora-loader --test
//! guest_msvc_exception_data` on native Apple Silicon.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use xenora_loader::module_graph::PackageModule;
use xenora_loader::module_layout::ModuleLayoutArena;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};
use xenora_loader::{ExitReason, ImportRegistry, PackageStartupLayout, run_package_startup};

const ROOT: &str = "msvc-exception-data.exe";
const PROVIDER: &str = "xenora_exception_data_provider.dll";

fn directory() -> &'static Path {
    static OUTPUT: OnceLock<PathBuf> = OnceLock::new();
    OUTPUT.get_or_init(|| {
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("msvc-exception-data-{}", std::process::id()));
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/pe/msvc-exception-data/build.sh");
        let build = Command::new("sh")
            .arg(&script)
            .arg(&directory)
            .output()
            .expect("run the exception-data witness builder");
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

fn fixture(name: &str) -> Vec<u8> {
    fs::read(directory().join(name)).unwrap_or_else(|error| panic!("read {name}: {error}"))
}

#[test]
fn owned_and_borrowed_exception_messages_stay_independent_across_dlls() {
    let root = fixture(ROOT);
    let provider = fixture(PROVIDER);
    let probe = probe_pe_bytes(&root, &ProbeConfig::default()).unwrap();
    assert_eq!(probe.import_error, None);
    for symbol in ["__std_exception_copy", "__std_exception_destroy"] {
        assert!(
            probe
                .imports
                .iter()
                .any(|import| import.dll == "vcruntime140.dll" && import.symbol == symbol),
            "missing vcruntime140.dll!{symbol}"
        );
    }

    for arena_base in [0x1_0000_0000, 0x4_0000_0000] {
        let package = [
            PackageModule {
                file_name: ROOT,
                bytes: &root,
            },
            PackageModule {
                file_name: PROVIDER,
                bytes: &provider,
            },
        ];
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
        let mut registry = ImportRegistry::new();
        register_standard_services(&mut registry, Arc::clone(&state));
        let result = run_package_startup(
            &package,
            PackageStartupLayout {
                arena: ModuleLayoutArena {
                    base: arena_base,
                    size: 0x1000_0000,
                },
                stack_top: 0x2_0001_0000,
                thread_tls_base: 0x3_0000_0000,
            },
            0,
            registry,
            2_000_000,
            Some((Arc::clone(&state), 256)),
        )
        .unwrap_or_else(|error| panic!("exception-data package {arena_base:#x}: {error}"));
        assert_eq!(
            result.execution.exit_reason,
            ExitReason::ProcessExit(0),
            "arena {arena_base:#x}"
        );
        assert_eq!(state.exit_status(), Some(0));
        assert_eq!(result.diagnostics.unresolved_imports().count(), 0);
    }
}

#[test]
fn invalid_exception_record_storage_is_refused_explicitly() {
    for name in [
        "invalid-null_copy.exe",
        "invalid-same_copy.exe",
        "invalid-null_destroy.exe",
    ] {
        let bytes = fixture(name);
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
            500_000,
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(
            result.execution.exit_reason,
            ExitReason::IllegalInstruction(0xFE),
            "{name}"
        );
        assert_eq!(state.exit_status(), None, "{name}");
    }

    let bytes = fixture("invalid-use_after_destroy.exe");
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
        500_000,
    )
    .expect("run the use-after-destroy control");
    assert_eq!(
        result.execution.exit_reason,
        ExitReason::ProcessExit(0xC000_0005),
        "released owned exception memory remained readable"
    );
    assert_eq!(state.exit_status(), None);
}
