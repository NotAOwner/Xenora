// SPDX-License-Identifier: GPL-3.0-or-later

//! Threadpool I/O completion objects through original byte-built PE32+ guests.

mod support;

use support::*;
use xenora_loader::scheduler::Outcome;

const KERNEL32: &str = "kernel32.dll";
const IMPORTS: &[(&str, &str)] = &[
    (KERNEL32, "GetLastError"),
    (KERNEL32, "CreateNamedPipeW"),
    (KERNEL32, "CreateFileW"),
    (KERNEL32, "WriteFile"),
    (KERNEL32, "CloseHandle"),
    (KERNEL32, "CreateThreadpoolIo"),
    (KERNEL32, "StartThreadpoolIo"),
    (KERNEL32, "CancelThreadpoolIo"),
    (KERNEL32, "WaitForThreadpoolIoCallbacks"),
    (KERNEL32, "CloseThreadpoolIo"),
    (KERNEL32, "Sleep"),
];

const OUT_INSTANCE: u64 = SCRATCH + 0x100;
const OUT_CONTEXT: u64 = SCRATCH + 0x108;
const OUT_OVERLAPPED: u64 = SCRATCH + 0x110;
const OUT_RESULT: u64 = SCRATCH + 0x118;
const OUT_BYTES: u64 = SCRATCH + 0x120;
const OUT_IO: u64 = SCRATCH + 0x128;
const COUNT: u64 = SCRATCH + 0x130;
const BUFFER: u64 = SCRATCH + 0x300;
const CTX: u64 = 0x51E0_10CA_11BA_0001;
const FILE_FLAG_OVERLAPPED: u64 = 0x4000_0000;
const PIPE_ACCESS_DUPLEX: u64 = 3;
const ERROR_IO_PENDING: u64 = 997;

fn push_u32(asm: &mut Vec<u8>, value: u32) {
    asm.extend_from_slice(&value.to_le_bytes());
}

fn io_callback() -> Vec<u8> {
    // PTP_WIN32_IO_CALLBACK(instance, context, overlapped, result, bytes, io).
    // Store the four register arguments and both Win64 stack arguments in the
    // contiguous output block at OUT_INSTANCE.
    let mut asm = Vec::new();
    asm.extend_from_slice(&[0x41, 0xBA]); // mov r10d, OUT_INSTANCE
    push_u32(&mut asm, OUT_INSTANCE as u32);
    asm.extend_from_slice(&[0x49, 0x89, 0x0A]); // mov [r10], rcx
    asm.extend_from_slice(&[0x49, 0x89, 0x52, 0x08]); // mov [r10+8], rdx
    asm.extend_from_slice(&[0x4D, 0x89, 0x42, 0x10]); // mov [r10+0x10], r8
    asm.extend_from_slice(&[0x4D, 0x89, 0x4A, 0x18]); // mov [r10+0x18], r9
    asm.extend_from_slice(&[0x48, 0x8B, 0x44, 0x24, 0x28]); // mov rax,[rsp+0x28]
    asm.extend_from_slice(&[0x49, 0x89, 0x42, 0x20]); // mov [r10+0x20], rax
    asm.extend_from_slice(&[0x48, 0x8B, 0x44, 0x24, 0x30]); // mov rax,[rsp+0x30]
    asm.extend_from_slice(&[0x49, 0x89, 0x42, 0x28]); // mov [r10+0x28], rax
    asm.extend_from_slice(&[0x41, 0xFF, 0x42, 0x30]); // inc dword [r10+0x30]
    asm.push(0xC3);
    asm
}

fn wide(guest: &mut Guest, address: u64, text: &str) -> u64 {
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    guest.memory.write_bytes(address, &bytes).unwrap();
    address
}

fn pipe(guest: &mut Guest) -> (u64, u64) {
    let name = wide(guest, SCRATCH + 0x700, r"\\.\pipe\xenora-tpio");
    let server = guest.call(
        "CreateNamedPipeW",
        &[
            name,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            0,
            1,
            32,
            32,
            0,
            0,
        ],
    );
    assert_ne!(server, u64::MAX);
    let client = guest.call(
        "CreateFileW",
        &[name, 0xC000_0000, 0, 0, 3, FILE_FLAG_OVERLAPPED, 0],
    );
    assert_ne!(client, u64::MAX);
    (server, client)
}

fn reset(guest: &mut Guest) {
    guest
        .memory
        .write_bytes(SCRATCH + 0x100, &[0; 0x40])
        .unwrap();
    guest
        .memory
        .write_bytes(SCRATCH + 0x180, &[0; 0x40])
        .unwrap();
}

fn sleep_once(guest: &mut Guest) {
    let report = guest.scheduled("Sleep", &[1], 1, 20_000);
    assert_eq!(report.outcome, Outcome::Halted);
}

fn make_io(guest: &mut Guest, server: u64) -> u64 {
    let io = guest.call("CreateThreadpoolIo", &[server, routine(0), CTX, 0]);
    assert_ne!(io, 0);
    io
}

fn write_pending(guest: &mut Guest, server: u64, overlapped: u64) {
    guest.memory.write_bytes(overlapped, &[0; 32]).unwrap();
    guest.memory.write_bytes(BUFFER, b"tpio!").unwrap();
    assert_eq!(
        guest.call(
            "WriteFile",
            &[server, BUFFER, 5, SCRATCH + 0x180, overlapped]
        ),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_PENDING);
}

#[test]
fn pipe_completion_invokes_the_six_argument_io_callback() {
    let mut guest = Guest::new(IMPORTS, &[io_callback()]);
    reset(&mut guest);
    let (server, client) = pipe(&mut guest);
    let io = make_io(&mut guest, server);
    let overlapped = SCRATCH + 0x200;

    guest.call("StartThreadpoolIo", &[io]);
    write_pending(&mut guest, server, overlapped);
    sleep_once(&mut guest);

    assert_eq!(guest.u32_at(COUNT), 1);
    assert_ne!(guest.u64_at(OUT_INSTANCE), 0);
    assert_eq!(guest.u64_at(OUT_CONTEXT), CTX);
    assert_eq!(guest.u64_at(OUT_OVERLAPPED), overlapped);
    assert_eq!(guest.u64_at(OUT_RESULT), 0);
    assert_eq!(guest.u64_at(OUT_BYTES), 5);
    assert_eq!(guest.u64_at(OUT_IO), io);

    guest.call("CloseThreadpoolIo", &[io]);
    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn canceling_a_start_notification_suppresses_the_completion_callback() {
    let mut guest = Guest::new(IMPORTS, &[io_callback()]);
    reset(&mut guest);
    let (server, client) = pipe(&mut guest);
    let io = make_io(&mut guest, server);
    let overlapped = SCRATCH + 0x200;

    guest.call("StartThreadpoolIo", &[io]);
    guest.call("CancelThreadpoolIo", &[io]);
    write_pending(&mut guest, server, overlapped);
    sleep_once(&mut guest);
    assert_eq!(guest.u32_at(COUNT), 0);

    guest.call("CloseThreadpoolIo", &[io]);
    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn invalid_io_objects_are_rejected() {
    let mut guest = Guest::new(IMPORTS, &[io_callback()]);
    assert_eq!(
        guest.call("CreateThreadpoolIo", &[0, routine(0), CTX, 0]),
        0
    );
    assert_eq!(guest.error(), 87);
    assert_eq!(
        guest.call("CreateThreadpoolIo", &[12345, routine(0), CTX, 0]),
        0
    );
    assert_eq!(guest.error(), 87);
    guest.call("StartThreadpoolIo", &[0]);
    assert_eq!(guest.error(), 87);
    guest.call("CloseThreadpoolIo", &[12345]);
    assert_eq!(guest.error(), 87);
}
