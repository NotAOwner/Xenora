// SPDX-License-Identifier: GPL-3.0-or-later

//! Process-wide Microsoft locale facet identifiers.
//!
//! The pinned public Microsoft STL sources define one writable `unsigned int
//! _Id_cnt` in `stl/src/locale0.cpp`; `locale::id::operator size_t()` assigns
//! `++_Id_cnt` to a zero id under the locale lock. The counter therefore
//! belongs to the guest process, not to the host: two fresh applications in
//! one host process must each start from zero.
//!
//! The expected values below come from that contract and the Microsoft x64
//! member convention (the object pointer in RCX), not from the service under
//! test. The counter is a 32-bit object and the id is a 64-bit `size_t`.

mod support;

use support::{Guest, RUNTIME_LIMIT, SCRATCH};
use xenora_loader::cpu::ExitReason;

const COUNTER: &str = "?_Id_cnt@id@locale@std@@0HA";
const OPERATOR: &str = "??Bid@locale@std@@QEAA_KXZ";
const IMPORTS: &[(&str, &str)] = &[("msvcp140.dll", COUNTER), ("msvcp140.dll", OPERATOR)];

/// Address of the writable counter object the guest sees.
fn counter_cell(guest: &Guest) -> u64 {
    guest
        .memory
        .read_u64(support::import_slot(IMPORTS, 0))
        .expect("counter import slot")
}

fn zeroed_id(guest: &mut Guest, offset: u64) -> u64 {
    let id = SCRATCH + offset;
    guest.memory.write_u64(id, 0).expect("id slot");
    id
}

#[test]
fn fresh_applications_restart_the_counter() {
    let mut first = Guest::new(IMPORTS, &[]);
    let first_id = zeroed_id(&mut first, 0x100);
    assert_eq!(first.call(OPERATOR, &[first_id]), 1);
    assert_eq!(first.memory.read_u32(counter_cell(&first)).unwrap(), 1);
    let second_id = zeroed_id(&mut first, 0x108);
    assert_eq!(first.call(OPERATOR, &[second_id]), 2);
    assert_eq!(first.memory.read_u32(counter_cell(&first)).unwrap(), 2);

    // A second fresh application in the same host process has its own
    // zero-based counter and must not observe the first application's two
    // allocations.
    let mut second = Guest::new(IMPORTS, &[]);
    let fresh_id = zeroed_id(&mut second, 0x100);
    assert_eq!(second.memory.read_u32(counter_cell(&second)).unwrap(), 0);
    assert_eq!(second.call(OPERATOR, &[fresh_id]), 1);
    assert_eq!(second.memory.read_u32(counter_cell(&second)).unwrap(), 1);

    // Allocating in the second application leaves the first application alone.
    assert_eq!(first.memory.read_u32(counter_cell(&first)).unwrap(), 2);
    assert_eq!(first.call(OPERATOR, &[second_id]), 2);
    assert_eq!(first.memory.read_u32(counter_cell(&first)).unwrap(), 2);
}

#[test]
fn the_writable_counter_and_the_operator_share_one_cell() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let cell = counter_cell(&guest);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 0);

    // A header-style caller that advanced the exported counter first: the
    // out-of-line operator must continue that sequence rather than start a
    // private one.
    guest.memory.write_u32(cell, 41).unwrap();
    let id = zeroed_id(&mut guest, 0x300);
    assert_eq!(guest.call(OPERATOR, &[id]), 42);
    assert_eq!(guest.memory.read_u64(id).unwrap(), 42);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 42);
}

#[test]
fn repeated_calls_return_the_stored_id_without_consuming_the_counter() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let cell = counter_cell(&guest);
    let id = zeroed_id(&mut guest, 0x400);
    assert_eq!(guest.call(OPERATOR, &[id]), 1);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 1);
    assert_eq!(guest.call(OPERATOR, &[id]), 1);
    assert_eq!(guest.call(OPERATOR, &[id]), 1);
    assert_eq!(guest.memory.read_u64(id).unwrap(), 1);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 1);
}

#[test]
fn preassigned_ids_are_preserved_without_consuming_the_counter() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let cell = counter_cell(&guest);
    let preassigned = SCRATCH + 0x500;
    guest.memory.write_u64(preassigned, 7).unwrap();
    assert_eq!(guest.call(OPERATOR, &[preassigned]), 7);
    assert_eq!(guest.memory.read_u64(preassigned).unwrap(), 7);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 0);

    // The next unassigned id still receives the first value.
    let next = zeroed_id(&mut guest, 0x508);
    assert_eq!(guest.call(OPERATOR, &[next]), 1);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), 1);
}

#[test]
fn exhaustion_stops_before_mutating_either_cell() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let cell = counter_cell(&guest);

    // The last representable 32-bit id is still allocatable.
    guest.memory.write_u32(cell, i32::MAX as u32 - 1).unwrap();
    let last = zeroed_id(&mut guest, 0x600);
    assert_eq!(guest.call(OPERATOR, &[last]), u64::from(i32::MAX as u32));
    assert_eq!(guest.memory.read_u32(cell).unwrap(), i32::MAX as u32);

    // The next allocation stops the guest and leaves the counter and the id
    // object exactly as they were.
    let refused = zeroed_id(&mut guest, 0x608);
    assert_eq!(guest.fails(OPERATOR, &[refused]), RUNTIME_LIMIT);
    assert_eq!(guest.memory.read_u32(cell).unwrap(), i32::MAX as u32);
    assert_eq!(guest.memory.read_u64(refused).unwrap(), 0);
}

#[test]
fn an_unreadable_id_pointer_is_a_memory_fault() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let (_, exit) = guest.run(OPERATOR, &[0]);
    assert!(
        matches!(exit, ExitReason::MemoryFault(_)),
        "expected a memory fault, got {exit:?}"
    );
}
