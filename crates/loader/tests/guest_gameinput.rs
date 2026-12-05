// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end GameInput v0 fixture coverage in the native DBT and interpreter.

use std::sync::Arc;
use xenora_loader::ExitReason;
use xenora_loader::cpu::CpuState;
use xenora_loader::import_table::ImportName;
use xenora_loader::imports::{ENTRY_RETURN, ImportRegistry};
use xenora_loader::memory::{GuestMemory, MemoryPermissions};
use xenora_loader::pe::ParsedPe;
use xenora_loader::scheduler::{Outcome, Scheduler};
use xenora_loader::services::{
    MockClock, ServicesState, XInputControllerState, register_standard_services,
};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup_scheduled};

const IMAGE: &[u8] = include_bytes!("../../../fixtures/pe/gameinput/gameinput_readings.exe");
const BUDGET: usize = 2_000_000;

fn layout() -> StartupLayout {
    StartupLayout {
        image_base: 0x2_5000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    }
}

fn pad(buttons: u16) -> XInputControllerState {
    XInputControllerState {
        buttons,
        left_trigger: 255,
        right_trigger: 128,
        left_x: 32767,
        left_y: -32768,
        right_x: 16384,
        right_y: -16384,
    }
}

fn instance() -> (Arc<ServicesState>, Arc<MockClock>, ImportRegistry) {
    let clock = Arc::new(MockClock::new(0));
    let state = Arc::new(ServicesState::new(clock.clone()));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));

    // Deterministic host injection invoked by the guest after registration.
    // It deliberately goes through the same ServicesState input bridge an
    // interactive host uses rather than mutating the COM implementation.
    let publish_state = Arc::clone(&state);
    let publish_clock = Arc::clone(&clock);
    registry.register_with_status(
        "xenora_gameinput_fixture.dll",
        "XenoraGameInputFixturePublish",
        xenora_loader::imports::ServiceStatus::Partial,
        move |args, _, _| {
            publish_clock.advance(1000);
            let buttons = match args.rcx {
                1 => 0x2000, // XInput B, public GameInput bit 0x8.
                2 => 0x4000, // XInput X, used after StopCallback.
                _ => return Ok(1),
            };
            if !publish_state.set_xinput_controller(0, Some(pad(buttons))) {
                return Ok(2);
            }
            Ok(0)
        },
    );

    assert!(state.set_xinput_controller(0, Some(pad(0x1000 | 0x0001))));
    assert!(state.publish_gameinput_keyboard_state([0, 2, 0, 0], 100));
    assert!(state.publish_gameinput_mouse_state(12, -7, 3, 1 | 4, 200));
    (state, clock, registry)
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

fn interpreter_fixture(registry: &mut ImportRegistry) -> (GuestMemory, CpuState) {
    let layout = layout();
    let pe = ParsedPe::parse(IMAGE).unwrap();
    let mut loaded = pe.load_into_memory(IMAGE).unwrap();
    let memory = &mut loaded.memory;
    map(memory, layout.stack_range(Some(IMAGE)).unwrap());
    map(memory, layout.tls_array_range().unwrap());
    let teb = layout.teb_range().unwrap();
    let gs_base = teb.start;
    map(memory, teb);
    memory.write_u64(gs_base + 0x30, gs_base).unwrap();
    memory.write_u64(gs_base + 0x58, layout.tls_base).unwrap();
    registry
        .bind_imports(&pe, IMAGE, pe.image_base, memory)
        .unwrap();
    let rsp = layout.stack_top - 40;
    memory.write_u64(rsp, ENTRY_RETURN).unwrap();
    let mut cpu = CpuState::new(loaded.entry_point, rsp);
    cpu.gs_base = gs_base;
    (loaded.memory, cpu)
}

#[test]
fn gameinput_readings_devices_and_callbacks_run_in_the_dbt() {
    let (state, _clock, registry) = instance();
    let result = run_synthetic_startup_scheduled(
        IMAGE,
        layout(),
        registry,
        Arc::clone(&state),
        BUDGET,
        256,
        |_| {},
    )
    .unwrap();
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
}

#[test]
fn gameinput_readings_devices_and_callbacks_run_in_the_interpreter() {
    let (state, _clock, mut registry) = instance();
    assert!(
        registry
            .resolve("gameinput.dll", &ImportName::Name("GameInputCreate".into()))
            .is_some()
    );
    let (mut memory, cpu) = interpreter_fixture(&mut registry);
    let report = Scheduler::new(Arc::clone(&state), 256)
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
        "unexpected interpreter outcome: {:?}",
        report.outcome
    );
}
