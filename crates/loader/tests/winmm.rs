// SPDX-License-Identifier: GPL-3.0-or-later

//! Multimedia time, timer, joystick and wave-device services, called by
//! translated guest code through a bound import table.
//!
//! Expected values come from the public `timeapi.h`, `joystickapi.h` and
//! `mmeapi.h` documentation, the Microsoft x64 calling convention and the
//! injected clock, not from the handlers.

mod support;

use std::sync::Arc;
use support::*;
use xenora_loader::cpu::ExitReason;
use xenora_loader::services::{Clock, JoystickState, MockClock, ServicesState};

const WINMM: &str = "winmm.dll";
const TICKS_PER_MILLI: u64 = 10_000;
const TIME_PERIODIC: u64 = 0x0000_0001;
/// Written by the timer callback: its five arguments and its call count.
const LOG: u64 = SCRATCH + 0x100;

const IMPORTS: &[(&str, &str)] = &[
    (WINMM, "timeGetTime"),
    (WINMM, "timeGetSystemTime"),
    (WINMM, "timeGetDevCaps"),
    (WINMM, "timeBeginPeriod"),
    (WINMM, "timeEndPeriod"),
    (WINMM, "timeSetEvent"),
    (WINMM, "timeKillEvent"),
    (WINMM, "joyGetNumDevs"),
    (WINMM, "joyGetPos"),
    (WINMM, "joyGetPosEx"),
    (WINMM, "waveOutGetNumDevs"),
    (WINMM, "waveInGetNumDevs"),
    (WINMM, "midiOutGetNumDevs"),
    (WINMM, "midiInGetNumDevs"),
    (WINMM, "auxGetNumDevs"),
];

fn guest(routines: &[Vec<u8>]) -> (Guest, Arc<MockClock>) {
    let clock = Arc::new(MockClock::new(0));
    let state = ServicesState::new(Arc::clone(&clock) as Arc<dyn Clock>);
    (Guest::with_state(IMPORTS, routines, state), clock)
}

/// `void CALLBACK TimeProc(UINT uTimerID, UINT uMsg, DWORD_PTR dwUser,
/// DWORD_PTR dw1, DWORD_PTR dw2)`: store every argument in `LOG`, count the
/// call and return. `dw2` is the fifth Win64 stack argument.
fn timer_routine() -> Vec<u8> {
    let mut code = vec![0x48, 0xB8]; // mov rax, LOG
    code.extend_from_slice(&LOG.to_le_bytes());
    code.extend_from_slice(&[
        0x48, 0x89, 0x08, // mov [rax], rcx
        0x48, 0x89, 0x50, 0x08, // mov [rax+8], rdx
        0x4C, 0x89, 0x40, 0x10, // mov [rax+16], r8
        0x4C, 0x89, 0x48, 0x18, // mov [rax+24], r9
        0x48, 0x8B, 0x4C, 0x24, 0x28, // mov rcx, [rsp+40]
        0x48, 0x89, 0x48, 0x20, // mov [rax+32], rcx
        0x48, 0xFF, 0x40, 0x28, // inc qword [rax+40]
        0xC3, // ret
    ]);
    code
}

#[test]
fn clock_milliseconds_follow_the_injected_clock() {
    let (mut guest, clock) = guest(&[]);
    assert_eq!(guest.call("timeGetTime", &[]), 0);
    clock.advance(10 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 10);
    clock.advance(990 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 1000);
    // The counter is monotone modulo 2^32 milliseconds.
    clock.advance((u64::from(u32::MAX) + 1 - 1000) * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 0);
}

#[test]
fn system_time_and_device_caps_use_the_documented_layout() {
    let (mut guest, clock) = guest(&[]);
    clock.advance(3 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetSystemTime", &[SCRATCH, 4]), 129);
    assert_eq!(guest.call("timeGetSystemTime", &[SCRATCH, 8]), 0);
    assert_eq!(guest.u32_at(SCRATCH), 1); // TIME_MS
    assert_eq!(guest.u32_at(SCRATCH + 4), 3); // u.ms
    // A larger buffer still receives the eight documented bytes.
    assert_eq!(guest.call("timeGetSystemTime", &[SCRATCH + 0x20, 12]), 0);
    assert_eq!(guest.u32_at(SCRATCH + 0x20), 1);
    assert_eq!(guest.u32_at(SCRATCH + 0x24), 3);
    assert!(matches!(
        guest.fails("timeGetSystemTime", &[SCRATCH + 0xFFC, 12]),
        ExitReason::MemoryFault(_)
    ));

    assert_eq!(guest.call("timeGetDevCaps", &[SCRATCH + 0x40, 4]), 97);
    assert_eq!(guest.call("timeGetDevCaps", &[SCRATCH + 0x40, 8]), 0);
    assert_eq!(guest.u32_at(SCRATCH + 0x40), 1); // wPeriodMin
    assert_eq!(guest.u32_at(SCRATCH + 0x44), 65_535); // wPeriodMax
    // A larger buffer is accepted, as the synthetic timer device does.
    assert_eq!(guest.call("timeGetDevCaps", &[SCRATCH + 0x40, 12]), 0);
    assert_eq!(guest.call("timeGetDevCaps", &[0, 8]), 97);
    assert!(matches!(
        guest.fails("timeGetDevCaps", &[SCRATCH + 0xFFC, 8]),
        ExitReason::MemoryFault(_)
    ));
}

#[test]
fn period_services_are_balanced_and_bounded() {
    let (mut guest, _) = guest(&[]);
    assert_eq!(guest.call("timeBeginPeriod", &[0]), 97);
    assert_eq!(guest.call("timeBeginPeriod", &[65_536]), 97);
    assert_eq!(guest.call("timeBeginPeriod", &[1]), 0);
    assert_eq!(guest.call("timeBeginPeriod", &[1]), 0);
    // Ending a period that was never begun fails.
    assert_eq!(guest.call("timeEndPeriod", &[2]), 97);
    assert_eq!(guest.call("timeEndPeriod", &[1]), 0);
    assert_eq!(guest.call("timeEndPeriod", &[1]), 0);
    assert_eq!(guest.call("timeEndPeriod", &[1]), 97);
    // The full documented 1-to-65535 millisecond range is accepted, and bits
    // above a 32-bit argument are not part of it.
    assert_eq!(guest.call("timeBeginPeriod", &[65_535]), 0);
    assert_eq!(guest.call("timeEndPeriod", &[0xFFFF_FFFF_0000_FFFF]), 0);
}

#[test]
fn multimedia_timer_calls_the_guest_callback_on_the_clock() {
    let (mut guest, clock) = guest(&[timer_routine()]);
    let id = guest.call("timeSetEvent", &[10, 10, routine(0), 0x1234, TIME_PERIODIC]);
    assert_ne!(id, 0);
    // Nothing is due before the delay has elapsed on the guest clock.
    assert_eq!(guest.call("timeGetTime", &[]), 0);
    assert_eq!(guest.u64_at(LOG + 40), 0);

    clock.advance(10 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 10);
    assert_eq!(guest.u64_at(LOG), id); // uTimerID
    assert_eq!(guest.u64_at(LOG + 8), 0); // uMsg: TIMER_CALLBACK_FUNCTION
    assert_eq!(guest.u64_at(LOG + 16), 0x1234); // dwUser
    assert_eq!(guest.u64_at(LOG + 24), 0); // dw1
    assert_eq!(guest.u64_at(LOG + 32), 0); // dw2
    assert_eq!(guest.u64_at(LOG + 40), 1); // one call

    // A periodic timer delivers one callback per elapsed interval.
    clock.advance(10 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 20);
    assert_eq!(guest.u64_at(LOG + 40), 2);

    assert_eq!(guest.call("timeKillEvent", &[id]), 0);
    assert_eq!(guest.call("timeKillEvent", &[id]), 11);
    clock.advance(10 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 30);
    assert_eq!(guest.u64_at(LOG + 40), 2);

    // A one-shot timer calls back once and then disappears.
    let once = guest.call("timeSetEvent", &[5, 10, routine(0), 0, 0]);
    assert_ne!(once, 0);
    clock.advance(5 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 35);
    assert_eq!(guest.u64_at(LOG + 40), 3);
    assert_eq!(guest.u64_at(LOG), once);
    clock.advance(10 * TICKS_PER_MILLI);
    assert_eq!(guest.call("timeGetTime", &[]), 45);
    assert_eq!(guest.u64_at(LOG + 40), 3);
    // Firing removed the one-shot timer, so killing it now fails.
    assert_eq!(guest.call("timeKillEvent", &[once]), 11);
    // A live timer can still be destroyed before it fires.
    let pending = guest.call("timeSetEvent", &[10, 10, routine(0), 0, 0]);
    assert_ne!(pending, 0);
    assert_eq!(guest.call("timeKillEvent", &[pending]), 0);

    // The documented failure is a null identifier and a delay outside range.
    assert_eq!(guest.call("timeSetEvent", &[0, 10, routine(0), 0, 0]), 0);
    assert_eq!(
        guest.call("timeSetEvent", &[10, 10, routine(0), 0, 65_536]),
        0
    );
    // Event-object callbacks and unknown flag bits are not modelled.
    assert_eq!(
        guest.call("timeSetEvent", &[10, 10, routine(0), 0, 0x10]),
        0
    );
    assert_eq!(
        guest.call("timeSetEvent", &[10, 10, routine(0), 0, 0x20]),
        0
    );
    assert_eq!(
        guest.call("timeSetEvent", &[10, 10, routine(0), 0, 0x8000]),
        0
    );

    // The callback pointer is not pre-validated, as on Windows: an invalid
    // callback is accepted and faults the guest when the timer fires.
    let invalid = guest.call("timeSetEvent", &[10, 10, 0, 0, 0]);
    assert_ne!(invalid, 0);
    clock.advance(10 * TICKS_PER_MILLI);
    assert!(matches!(
        guest.fails("timeGetTime", &[]),
        ExitReason::MemoryFault(_)
    ));

    // The timer table is bounded, and every live timer can still be killed.
    let mut ids = Vec::new();
    for _ in 0..16 {
        let id = guest.call("timeSetEvent", &[1000, 10, routine(0), 0, 0]);
        assert_ne!(id, 0);
        ids.push(id);
    }
    assert_eq!(guest.call("timeSetEvent", &[1000, 10, routine(0), 0, 0]), 0);
    for id in ids {
        assert_eq!(guest.call("timeKillEvent", &[id]), 0);
    }
}

#[test]
fn joystick_snapshots_round_trip_through_the_documented_structures() {
    let (mut guest, _) = guest(&[]);
    let snapshot = JoystickState {
        x: 100,
        y: 200,
        z: 300,
        r: 400,
        u: 500,
        v: 600,
        buttons: 0x21,
        point_of_view: 9000,
    };
    assert!(guest.state.set_joystick(0, Some(snapshot)));
    assert!(!guest.state.set_joystick(4, Some(snapshot)));

    assert_eq!(guest.call("joyGetNumDevs", &[]), 4);
    // Identifier outside the four modeled slots and unplugged slot.
    // A null info is checked before the identifier, as Wine does.
    assert_eq!(guest.call("joyGetPosEx", &[4, 0]), 11);
    assert_eq!(guest.call("joyGetPosEx", &[1, 0]), 11);
    assert_eq!(guest.call("joyGetPosEx", &[4, SCRATCH]), 165);
    assert_eq!(guest.call("joyGetPosEx", &[1, SCRATCH]), 167);
    // The caller must set dwSize and dwFlags first.
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 11);
    guest.memory.write_u32(SCRATCH, 52).unwrap();
    guest.memory.write_u32(SCRATCH + 4, 0xff).unwrap();
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 0);
    assert_eq!(guest.u32_at(SCRATCH), 52);
    assert_eq!(guest.u32_at(SCRATCH + 4), 0xff);
    assert_eq!(guest.u32_at(SCRATCH + 8), 100);
    assert_eq!(guest.u32_at(SCRATCH + 12), 200);
    assert_eq!(guest.u32_at(SCRATCH + 16), 300);
    assert_eq!(guest.u32_at(SCRATCH + 20), 400);
    assert_eq!(guest.u32_at(SCRATCH + 24), 500);
    assert_eq!(guest.u32_at(SCRATCH + 28), 600);
    assert_eq!(guest.u32_at(SCRATCH + 32), 0x21);
    assert_eq!(guest.u32_at(SCRATCH + 36), 2); // count of pressed buttons
    assert_eq!(guest.u32_at(SCRATCH + 40), 9000);
    assert_eq!(guest.u32_at(SCRATCH + 48), 0);

    // A larger JOYINFOEX is accepted; the first 52 bytes are written.
    guest.memory.write_u32(SCRATCH, 56).unwrap();
    guest.memory.write_u32(SCRATCH + 4, 0xff).unwrap();
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 0);
    assert_eq!(guest.u32_at(SCRATCH + 36), 2);
    assert_eq!(guest.call("joyGetPosEx", &[0, 0]), 11);

    // Zero flags is refused, and unsupported flags are cleared.
    guest.memory.write_u32(SCRATCH + 4, 0).unwrap();
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 11);
    assert_eq!(guest.call("joyGetPosEx", &[0, 0]), 11);
    guest.memory.write_u32(SCRATCH + 4, 0x801).unwrap();
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 0);
    assert_eq!(guest.u32_at(SCRATCH + 4), 0x1);
    assert_eq!(guest.u32_at(SCRATCH + 8), 100);
    assert_eq!(guest.u32_at(SCRATCH + 12), 0);

    // The classic JOYINFO carries the first three axes and the buttons.
    assert_eq!(guest.call("joyGetPos", &[0, SCRATCH + 0x100]), 0);
    assert_eq!(guest.u32_at(SCRATCH + 0x100), 100);
    assert_eq!(guest.u32_at(SCRATCH + 0x104), 200);
    assert_eq!(guest.u32_at(SCRATCH + 0x108), 300);
    assert_eq!(guest.u32_at(SCRATCH + 0x10C), 0x21);
    assert_eq!(guest.call("joyGetPos", &[4, SCRATCH + 0x100]), 165);
    assert_eq!(guest.call("joyGetPos", &[1, SCRATCH + 0x100]), 167);
    assert_eq!(guest.call("joyGetPos", &[0, 0]), 11);
    assert_eq!(guest.call("joyGetPos", &[4, 0]), 11);

    assert!(guest.state.set_joystick(0, None));
    assert_eq!(guest.call("joyGetPosEx", &[0, SCRATCH]), 167);
    assert_eq!(guest.call("joyGetPos", &[0, SCRATCH + 0x100]), 167);
}

#[test]
fn wave_counts_report_no_devices() {
    let (mut guest, _) = guest(&[]);
    for symbol in [
        "waveOutGetNumDevs",
        "waveInGetNumDevs",
        "midiOutGetNumDevs",
        "midiInGetNumDevs",
        "auxGetNumDevs",
    ] {
        assert_eq!(guest.call(symbol, &[]), 0, "{symbol}");
    }
}
