// SPDX-License-Identifier: GPL-3.0-or-later

//! Original compiled Microsoft x64 caller for the process-wide locale facet
//! identifier counter.
//!
//! Microsoft STL defines one writable `unsigned int _Id_cnt` in
//! `stl/src/locale0.cpp` and assigns `++_Id_cnt` to a zero `locale::id` inside
//! `locale::id::operator size_t()` (`stl/inc/xlocale`). The fixture imports
//! the counter as data and the operator as a member function, then checks
//! that both name one counter. It is run twice in this host process: a fresh
//! application must start from zero again, which is the failure the issue
//! reports when the counter is host-wide instead of process-wide.
//!
//! Run `cargo test --locked -p xenora-loader --test guest_msvc_locale_facet_ids`
//! on Apple Silicon. No Windows or Xbox execution is claimed.

use std::sync::Arc;
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::ImportRegistry;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};

const FIXTURE: &[u8] = include_bytes!("../../../fixtures/pe/msvc-locale-facet-ids.exe");

fn run_fresh_application() -> ExitReason {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, state);
    let result = run_synthetic_startup(
        FIXTURE,
        StartupLayout {
            image_base: 0x1_4000_0000,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        },
        registry,
        2_000_000,
    )
    .expect("the fixture starts");
    result.execution.exit_reason
}

#[test]
fn compiled_caller_observes_one_process_wide_counter() {
    assert_eq!(run_fresh_application(), ExitReason::ProcessExit(0));
}

#[test]
fn a_second_fresh_application_restarts_the_counter() {
    assert_eq!(run_fresh_application(), ExitReason::ProcessExit(0));
    assert_eq!(run_fresh_application(), ExitReason::ProcessExit(0));
}
