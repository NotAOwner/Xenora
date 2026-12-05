// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end execution of the documented delay-load failure hook.
//!
//! The fixture images statically import `DelayLoadFailureHook` from
//! `api-ms-win-core-delayload-l1-1-0.dll` and delay-load one procedure from a
//! DLL that is never provisioned. Starting the image proves the export binds;
//! the caught variant proves the raised `VcppException` reaches a guest
//! `__except` filter with the documented code and `DelayLoadInfo` record, and
//! the unhandled variant proves Xenora's default action ends the process with
//! that code.

use std::path::PathBuf;
use std::process::{Command, Output};

use xenora_loader::import_table::ImportName;
use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};

const HOOK: &str = "DelayLoadFailureHook";
const DELAYED: &str = "xenora_absent.dll";

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/pe/delay-failure-hook")
}

fn run(variant: &str, arguments: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_xenora"));
    command.args([
        "run",
        "--experimental",
        "--max-steps",
        "200000",
        "--wall-seconds",
        "10",
    ]);
    command.args(arguments);
    // `--pe` takes the executable immediately after it.
    command.arg("--pe");
    command.arg(fixtures().join(format!("delay-failure-{variant}.exe")));
    command
        .output()
        .expect("run the delay-load failure-hook fixture")
}

/// The image's tables are what the runtime sees: an ordinary import of the
/// hook, which has to bind for the image to start, and one delayed import of a
/// DLL no run provides.
#[test]
fn the_image_imports_the_hook_and_delays_an_absent_dll() {
    let bytes = std::fs::read(fixtures().join("delay-failure-caught.exe")).unwrap();
    let report = probe_pe_bytes(&bytes, &ProbeConfig::default()).unwrap();
    assert_eq!(report.import_error, None);
    assert_eq!(report.delay_import_error, None);
    let hook = report
        .imports
        .iter()
        .find(|entry| entry.dll == "api-ms-win-core-delayload-l1-1-0.dll" && entry.symbol == HOOK)
        .expect("the hook is an ordinary import");
    assert!(hook.is_supported, "DelayLoadFailureHook binds");
    let delayed: Vec<_> = report
        .delayed_imports
        .iter()
        .map(|entry| (entry.dll.as_str(), entry.import_name.clone()))
        .collect();
    assert_eq!(delayed, [(DELAYED, ImportName::Name("AbsentProc".into()))]);
}

/// The guest exits 0 only when its filter accepts the raise: code
/// `VcppException(ERROR_SEVERITY_ERROR, ERROR_MOD_NOT_FOUND)`, one information
/// slot, and a `DelayLoadInfo` naming the absent DLL and procedure with the
/// documented size, flag, error and zeroed descriptor, thunk, module and
/// procedure fields.
#[test]
fn the_hook_raises_an_exception_a_guest_filter_accepts() {
    let output = run("caught", &[]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Nothing handles the raise, so the documented default action ends the guest
/// with 0xC06D007E. The host clamps its own exit status, so the startup report
/// carries the guest's exact status.
#[test]
fn an_unhandled_raise_ends_the_guest_with_the_documented_code() {
    let output = run("unhandled", &["--startup-report"]);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(126),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    // The startup report is an `xenora-startup` line on standard error.
    assert!(
        stderr.contains(r#""guest_status":3228369022"#),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stderr.contains("0xc06d007e"), "stderr: {stderr}");
}
