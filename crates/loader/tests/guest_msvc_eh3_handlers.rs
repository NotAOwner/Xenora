// SPDX-License-Identifier: GPL-3.0-or-later
//! Original Microsoft x64 EH3 nested-handler guests crossing an EXE, relay
//! DLL and provider DLL. Run `cargo test --locked -p xenora-loader --test
//! guest_msvc_eh3_handlers` on native Apple Silicon.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};

use xenora_loader::module_graph::PackageModule;
use xenora_loader::module_layout::ModuleLayoutArena;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::{ExitReason, ImportRegistry, PackageStartupLayout, run_package_startup};

const ROOT: &str = "msvc-eh3-handlers.exe";
const RELAY: &str = "xenora_eh3_handler_relay.dll";
const PROVIDER: &str = "xenora_eh3_handler_provider.dll";

fn directory() -> &'static Path {
    static OUTPUT: OnceLock<PathBuf> = OnceLock::new();
    OUTPUT.get_or_init(|| {
        let directory = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("msvc-eh3-handlers-{}", std::process::id()));
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/pe/msvc-eh3-handlers/build.sh");
        let build = Command::new("sh")
            .arg(&script)
            .arg(&directory)
            .output()
            .expect("run the Microsoft EH3 handler fixture builder");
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

#[test]
fn nested_try_ranges_are_searched_innermost_first_in_clause_order() {
    let root = fs::read(directory().join(ROOT)).expect("read root image");
    let relay = fs::read(directory().join(RELAY)).expect("read relay image");
    let provider = fs::read(directory().join(PROVIDER)).expect("read provider image");
    let probe = probe_pe_bytes(&root, &ProbeConfig::default()).expect("inspect root imports");
    assert_eq!(probe.import_error, None);
    assert!(
        probe
            .imports
            .iter()
            .any(|import| import.dll == "vcruntime140.dll" && import.symbol == "__CxxFrameHandler3"),
        "the original guest carries the compiler-emitted EH3 handler import"
    );

    for arena_base in [0x1_0000_0000, 0x4_0000_0000] {
        for quantum in [64, 1024] {
            let package = [
                PackageModule {
                    file_name: ROOT,
                    bytes: &root,
                },
                PackageModule {
                    file_name: RELAY,
                    bytes: &relay,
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
                20_000_000,
                Some((Arc::clone(&state), quantum)),
            )
            .unwrap_or_else(|error| {
                panic!("EH3 handlers arena {arena_base:#x} quantum {quantum}: {error}")
            });
            assert_eq!(
                result.execution.exit_reason,
                ExitReason::ProcessExit(0),
                "arena {arena_base:#x} quantum {quantum}"
            );
            assert_eq!(state.exit_status(), Some(0));
            assert_eq!(result.diagnostics.unresolved_imports().count(), 0);
        }
    }
}
