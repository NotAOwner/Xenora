// SPDX-License-Identifier: GPL-3.0-or-later

//! Freestanding PE32+ witness with independent Win64 interface declarations.
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use xenora_loader::import_table::ImportName;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupEvent, StartupLayout, run_synthetic_startup_interpreted_scheduled,
    run_synthetic_startup_scheduled,
};
use xenora_loader::{ExitReason, ImportRegistry};

const EXPORTS: &[&str] = &[
    "StgCreateStorageEx",
    "StgOpenStorageEx",
    "StgCreateDocfile",
    "StgOpenStorage",
    "StgIsStorageFile",
    "StgIsStorageILockBytes",
    "StgCreateDocfileOnILockBytes",
    "StgOpenStorageOnILockBytes",
    "CreateILockBytesOnHGlobal",
    "GetHGlobalFromILockBytes",
    "WriteClassStg",
    "ReadClassStg",
    "WriteFmtUserTypeStg",
    "ReadFmtUserTypeStg",
    "StgSetTimes",
];

#[test]
fn guest_ole32_cfb_witness() {
    let directory =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ole32-cfb-{}", std::process::id()));
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pe/ole32-cfb-storage/build.sh");
    let build = Command::new("sh")
        .arg(&script)
        .arg(&directory)
        .output()
        .expect("run the structured storage fixture builder");
    assert!(
        build.status.success(),
        "{} failed:\n{}{}",
        script.display(),
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let executable = fs::read(directory.join("witness.exe")).expect("read guest PE");

    for (quantum, interpreted) in [(1usize, false), (64, false), (1, true), (64, true)] {
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
        let mut registry = ImportRegistry::new();
        register_standard_services(&mut registry, Arc::clone(&state));
        for symbol in EXPORTS {
            assert!(
                registry
                    .resolve("ole32.dll", &ImportName::Name((*symbol).to_owned()))
                    .is_some(),
                "ole32.dll missing {symbol}"
            );
        }
        let layout = StartupLayout {
            image_base: 0x2_5000_0000,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        };
        let mut entering = false;
        let context = format!("quantum {quantum}, interpreted {interpreted}");
        let result = if interpreted {
            run_synthetic_startup_interpreted_scheduled(
                &executable,
                layout,
                registry,
                Arc::clone(&state),
                5_000_000,
                quantum,
                |event| entering |= matches!(event, StartupEvent::Entering { .. }),
            )
        } else {
            run_synthetic_startup_scheduled(
                &executable,
                layout,
                registry,
                Arc::clone(&state),
                5_000_000,
                quantum,
                |event| entering |= matches!(event, StartupEvent::Entering { .. }),
            )
        };
        let run = result.unwrap_or_else(|error| panic!("{context}: {error:#}"));
        assert!(entering, "{context}");
        assert_eq!(
            run.execution.exit_reason,
            ExitReason::ProcessExit(0),
            "{context}"
        );
        assert_eq!(state.exit_status(), Some(0), "{context}");
        assert_eq!(state.open_handle_count(), 0, "{context}");
        if !interpreted {
            assert!(run.dbt_metrics.native_bytes_emitted > 0, "{context}");
        }
    }
}
