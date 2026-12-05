// SPDX-License-Identifier: GPL-3.0-or-later

//! Original compiler-linked AMD64 diagnostics witness on both guest CPU engines.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use xenora_loader::cpu::ExitReason;
use xenora_loader::module_graph::PackageModule;
use xenora_loader::module_layout::ModuleLayoutArena;
use xenora_loader::module_store::ProvisionedModuleStore;
use xenora_loader::package::{PackageStartupLayout, run_package_startup};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup_interpreted_scheduled, run_synthetic_startup_scheduled,
};
use xenora_loader::{ImportRegistry, MockClock, ServicesState, register_standard_services};

const EXE: &str = "dbghelp.exe";
const DLL: &str = "xenora_diagnostics.dll";
const LAYOUT: StartupLayout = StartupLayout {
    image_base: 0x1_5000_0000,
    stack_top: 0x2_0001_0000,
    tls_base: 0x3_0000_0000,
};

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn compiled_diagnostics_cross_dll_and_dump_on_both_engines() {
    let output =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dbghelp-{}", std::process::id()));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pe/dbghelp");
    let build = Command::new("sh")
        .arg(source.join("build.sh"))
        .arg(&output)
        .output()
        .expect("run native fixture builder");
    assert!(
        build.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let exe = fs::read(output.join(EXE)).unwrap();
    let dll: Arc<[u8]> = fs::read(output.join(DLL)).unwrap().into();
    for interpreter in [false, true] {
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
        let mut imports = ImportRegistry::new();
        register_standard_services(&mut imports, Arc::clone(&state));
        let mut store = ProvisionedModuleStore::new();
        store.insert(DLL, Arc::clone(&dll), &imports).unwrap();
        state.set_provisioned_modules(store);
        state.set_spawn_image(EXE, &exe);
        let run = if interpreter {
            run_synthetic_startup_interpreted_scheduled(
                &exe,
                LAYOUT,
                imports,
                Arc::clone(&state),
                5_000_000,
                64,
                |_| {},
            )
        } else {
            run_synthetic_startup_scheduled(
                &exe,
                LAYOUT,
                imports,
                Arc::clone(&state),
                5_000_000,
                64,
                |_| {},
            )
        }
        .unwrap();
        assert_eq!(
            run.execution.exit_reason,
            ExitReason::ProcessExit(0),
            "interpreter={interpreter}; a nonzero exit identifies entry.cpp's failing line"
        );
        assert_eq!(state.open_handle_count(), 0);
        verify_dump(&state);
    }
    let static_exe = fs::read(output.join("static").join(EXE)).unwrap();
    let package = [
        PackageModule {
            file_name: EXE,
            bytes: &static_exe,
        },
        PackageModule {
            file_name: DLL,
            bytes: &dll,
        },
    ];
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let run = run_package_startup(
        &package,
        PackageStartupLayout {
            arena: ModuleLayoutArena {
                base: LAYOUT.image_base,
                size: 0x1000_0000,
            },
            stack_top: LAYOUT.stack_top,
            thread_tls_base: LAYOUT.tls_base,
        },
        0,
        imports,
        5_000_000,
        Some((Arc::clone(&state), 64)),
    )
    .unwrap();
    assert_eq!(
        run.execution.exit_reason,
        ExitReason::ProcessExit(0),
        "explicit package witness"
    );
    assert!(run.dbt_metrics.native_bytes_emitted > 0);
    assert_eq!(state.open_handle_count(), 0);
    verify_dump(&state);
}

fn verify_dump(state: &ServicesState) {
    let dump = state
        .file_contents("C:\\crash.dmp")
        .expect("guest VFS dump");
    assert_eq!(&dump[..4], b"MDMP");
    assert_eq!(word(&dump, 4) & 0xffff, 0xa793);
    let count = word(&dump, 8) as usize;
    assert_eq!(count, 5);
    let directory = word(&dump, 12) as usize;
    let mut kinds = Vec::new();
    for i in 0..count {
        let entry = directory + 12 * i;
        kinds.push(word(&dump, entry));
        let size = word(&dump, entry + 4) as usize;
        let rva = word(&dump, entry + 8) as usize;
        assert!(rva >= directory + count * 12 && rva + size <= dump.len());
    }
    kinds.sort_unstable();
    assert_eq!(kinds, [3, 4, 5, 6, 7]);
}
