// SPDX-License-Identifier: GPL-3.0-or-later
//! Original Microsoft FH4 hierarchy witness compiled by the public experimental
//! Clang implementation recorded in fixtures/pe/msvc-eh4-hierarchy.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use xenora_loader::cpu::CpuState;
use xenora_loader::imports::ENTRY_RETURN;
use xenora_loader::memory::{GuestMemory, MemoryPermissions};
use xenora_loader::module_exceptions::register_module_exception_directories;
use xenora_loader::module_graph::PackageModule;
use xenora_loader::module_layout::ModuleLayoutArena;
use xenora_loader::module_memory::{ExplicitModuleImage, ModuleReservation};
use xenora_loader::pe::ParsedPe;
use xenora_loader::scheduler::{Outcome, Scheduler};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::{ExitReason, ImportRegistry, PackageStartupLayout, run_package_startup};

fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/pe/msvc-eh4-hierarchy")
            .join(name),
    )
    .expect("read FH4 fixture")
}

fn run_bytes(name: &str, root: &[u8]) -> xenora_loader::PackageStartupResult {
    let package = [PackageModule {
        file_name: name,
        bytes: root,
    }];
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    run_package_startup(
        &package,
        PackageStartupLayout {
            arena: ModuleLayoutArena {
                base: 0x1_0000_0000,
                size: 0x1000_0000,
            },
            stack_top: 0x2_0001_0000,
            thread_tls_base: 0x3_0000_0000,
        },
        0,
        registry,
        20_000_000,
        Some((Arc::clone(&state), 256)),
    )
    .expect("run FH4 guest")
}

fn run(name: &str) -> xenora_loader::PackageStartupResult {
    run_bytes(name, &fixture(name))
}

fn run_interpreter_fixture(name: &str) -> (ExitReason, GuestMemory) {
    run_interpreter_bytes(name, &fixture(name))
}

fn corrupt_hierarchy(offset: usize, bytes: &[u8]) -> Vec<u8> {
    let mut image = fixture("hierarchy.exe");
    image[offset..offset + bytes.len()].copy_from_slice(bytes);
    image
}

fn assert_invalid_unwind(image: &[u8]) {
    assert_eq!(
        run_bytes("corrupt-hierarchy.exe", image)
            .execution
            .exit_reason,
        ExitReason::InvalidUnwind
    );
    let (reason, _) = run_interpreter_bytes("corrupt-hierarchy.exe", image);
    assert_eq!(reason, ExitReason::InvalidUnwind);
}

fn map(memory: &mut GuestMemory, base: u64, size: usize) {
    memory
        .map_region(base, size, MemoryPermissions::READ_WRITE)
        .unwrap();
}

/// Build the same single-image startup state without the DBT-only startup
/// driver, then execute it through the scheduler's interpreter engine.
fn run_interpreter_bytes(name: &str, bytes: &[u8]) -> (ExitReason, GuestMemory) {
    let pe = ParsedPe::parse(bytes).unwrap();
    let mut loaded = pe.load_into_memory(bytes).unwrap();
    let base = pe.image_base;
    let reservation = ModuleReservation {
        image_index: 0,
        base,
        end: base + u64::from(pe.size_of_image),
        used_preferred_base: true,
        entry_point: Some(loaded.entry_point),
    };
    let image = ExplicitModuleImage { pe: &pe, bytes };
    register_module_exception_directories(
        std::slice::from_ref(&image),
        std::slice::from_ref(&reservation),
        &mut loaded.memory,
    )
    .unwrap();

    let stack_top = 0x2_0001_0000u64;
    let stack_base = 0x2_0000_0000u64;
    let tls_base = 0x3_0000_0000u64;
    let teb = 0x3_0001_0000u64;
    let memory = &mut loaded.memory;
    map(memory, stack_base, 0x10000);
    map(memory, tls_base, 0x1000);
    map(memory, teb, 0x2000);
    memory.write_u64(teb + 0x08, stack_top).unwrap();
    memory.write_u64(teb + 0x10, stack_base).unwrap();
    memory.write_u64(teb + 0x30, teb).unwrap();
    memory.write_u64(teb + 0x58, tls_base).unwrap();

    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    registry.bind_imports(&pe, bytes, base, memory).unwrap();
    memory
        .map_region(
            xenora_loader::imports::RETURN_SENTINEL_PAGE,
            0x1000,
            MemoryPermissions::NO_ACCESS,
        )
        .unwrap();
    let rsp = stack_top - 40;
    memory.write_u64(rsp, ENTRY_RETURN).unwrap();
    let mut cpu = CpuState::new(loaded.entry_point, rsp);
    cpu.gs_base = teb;
    let report = Scheduler::new(state, 256)
        .run_interpreter(&registry, memory, &cpu, 20_000_000)
        .unwrap();
    let reason = match report.outcome {
        Outcome::Fault { reason, .. } => reason,
        Outcome::Halted => ExitReason::Halt,
        other => panic!("interpreter outcome for {name}: {other:?}"),
    };
    (reason, loaded.memory)
}

#[test]
fn fh4_control_completes() {
    assert_eq!(
        run("control.exe").execution.exit_reason,
        ExitReason::ProcessExit(0)
    );
}

#[test]
fn fh4_hierarchy_catches_through_base_and_rethrows() {
    assert_eq!(
        run("hierarchy.exe").execution.exit_reason,
        ExitReason::ProcessExit(0)
    );
}

#[test]
fn fh4_hierarchy_is_identical_in_the_interpreter() {
    let (reason, memory) = run_interpreter_fixture("hierarchy.exe");
    assert_eq!(reason, ExitReason::ProcessExit(0));
    assert_eq!(memory.read_u64(0x1_4000_30a8).unwrap(), 12_345_678_901);
    assert_eq!(memory.read_u32(0x1_4000_30b0).unwrap(), 1);
}

#[test]
fn fh4_control_is_identical_in_the_interpreter() {
    let (reason, _) = run_interpreter_fixture("control.exe");
    assert_eq!(reason, ExitReason::ProcessExit(0));
}

#[test]
fn fh4_copy_constructor_is_invoked_before_the_by_value_catch() {
    assert_eq!(
        run("copy.exe").execution.exit_reason,
        ExitReason::ProcessExit(0)
    );
    let (reason, memory) = run_interpreter_fixture("copy.exe");
    assert_eq!(reason, ExitReason::ProcessExit(0));
    // 1: scalar-by-value catch after the earlier mismatched class handler;
    // 2: catch-object copy constructor; 5: throwing-frame cleanup; 3: catch
    // body; the two 4 digits are the catch copy and exception destructors.
    // Constructor-before-unwind ordering is therefore observable as 125344.
    assert_eq!(memory.read_u64(0x1_4000_3078).unwrap(), 125_344);
    assert_eq!(memory.read_u32(0x1_4000_3080).unwrap(), 1);
}

#[test]
fn fh4_noexcept_terminates_before_cleanup_outside_its_boundary() {
    assert_eq!(
        run("noexcept.exe").execution.exit_reason,
        ExitReason::ProcessExit(3)
    );
    let (reason, memory) = run_interpreter_fixture("noexcept.exe");
    assert_eq!(reason, ExitReason::ProcessExit(3));
    // The automatic object enclosing the noexcept boundary is not destroyed
    // after termination begins, so its digit never enters the trace.
    assert_eq!(memory.read_u64(0x1_4000_3018).unwrap(), 0);
}

#[test]
fn fh4_rejects_a_funcinfo_rva_outside_the_image() {
    // First function's UNWIND_INFO handler-data field (RVA 0x2318 in the
    // image, file offset 0xd18) normally contains FuncInfo4 RVA 0x234a.
    assert_invalid_unwind(&corrupt_hierarchy(0xd18, &0x7fff_ffffu32.to_le_bytes()));
}

#[test]
fn fh4_rejects_an_unwind_transition_to_the_same_state() {
    // The second row of the first unwind map is at file offset 0xd49. Its
    // compact value normally encodes a backward transition; zero names the
    // row itself and is structurally illegal.
    assert_invalid_unwind(&corrupt_hierarchy(0xd49, &[0]));
}

#[test]
fn fh4_rejects_try_high_below_try_low() {
    // First try row: tryLow byte at file offset 0xd40, tryHigh at 0xd41.
    // Both values use one-byte compact encoding (value shifted left one bit).
    assert_invalid_unwind(&corrupt_hierarchy(0xd40, &[2]));
}
