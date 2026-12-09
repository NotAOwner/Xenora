// SPDX-License-Identifier: GPL-3.0-or-later

//! Pending overlapped named-pipe operations, completion reporting and cancellation.

mod support;

use support::*;
use xenora_loader::cpu::Register;

const KERNEL32: &str = "kernel32.dll";
const IMPORTS: &[(&str, &str)] = &[
    (KERNEL32, "GetLastError"),
    (KERNEL32, "CreateNamedPipeW"),
    (KERNEL32, "CreateFileW"),
    (KERNEL32, "ConnectNamedPipe"),
    (KERNEL32, "ReadFile"),
    (KERNEL32, "WriteFile"),
    (KERNEL32, "ReadFileEx"),
    (KERNEL32, "WriteFileEx"),
    (KERNEL32, "SleepEx"),
    (KERNEL32, "GetOverlappedResult"),
    (KERNEL32, "GetOverlappedResultEx"),
    (KERNEL32, "CancelIo"),
    (KERNEL32, "CancelIoEx"),
    (KERNEL32, "CreateIoCompletionPort"),
    (KERNEL32, "GetQueuedCompletionStatus"),
    (KERNEL32, "CreateEventW"),
    (KERNEL32, "CloseHandle"),
];

const BUFFER: u64 = SCRATCH + 0x300;
const FILE_FLAG_OVERLAPPED: u64 = 0x4000_0000;
const PIPE_ACCESS_DUPLEX: u64 = 3;
const ERROR_IO_PENDING: u64 = 997;
const ERROR_IO_INCOMPLETE: u64 = 996;
const ERROR_OPERATION_ABORTED: u64 = 995;
const STATUS_PENDING: u64 = 0x103;
const STATUS_CANCELLED: u64 = 0xC000_0120;

fn wide(guest: &mut Guest, address: u64, text: &str) -> u64 {
    let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    guest.memory.write_bytes(address, &bytes).unwrap();
    address
}

fn overlapped_pipe(guest: &mut Guest, name: &str) -> (u64, u64) {
    let name = wide(guest, SCRATCH + 0x700, name);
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

fn zero_overlapped(guest: &mut Guest, address: u64) {
    guest.memory.write_bytes(address, &[0; 32]).unwrap();
}

#[test]
fn overlapped_pipe_write_pends_then_get_overlapped_result_reports_completion() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let (server, client) = overlapped_pipe(&mut guest, r"\\.\pipe\xenora-async-write");
    let overlapped = SCRATCH + 0x100;
    let count = SCRATCH + 0x180;
    zero_overlapped(&mut guest, overlapped);
    guest.memory.write_bytes(BUFFER, b"pipe!").unwrap();

    assert_eq!(
        guest.call("WriteFile", &[server, BUFFER, 5, count, overlapped]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_PENDING);
    assert_eq!(guest.u64_at(overlapped), STATUS_PENDING);
    assert_eq!(guest.u64_at(overlapped + 8), 0);
    assert_eq!(
        guest.call("GetOverlappedResult", &[server, overlapped, count, 0]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_INCOMPLETE);

    let report = guest.scheduled(
        "GetOverlappedResult",
        &[server, overlapped, count, 0],
        1,
        1_000,
    );
    assert_eq!(report.main.get(Register::Rax), 1);
    assert_eq!(guest.u32_at(count), 5);
    assert_eq!(guest.u64_at(overlapped), 0);
    assert_eq!(guest.u64_at(overlapped + 8), 5);

    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn cancel_io_ex_completes_a_pending_pipe_read_as_aborted() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let (server, client) = overlapped_pipe(&mut guest, r"\\.\pipe\xenora-async-cancel");
    let overlapped = SCRATCH + 0x100;
    let count = SCRATCH + 0x180;
    zero_overlapped(&mut guest, overlapped);

    assert_eq!(
        guest.call("ReadFile", &[server, BUFFER, 8, count, overlapped]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_PENDING);
    assert_eq!(
        guest.call("GetOverlappedResultEx", &[server, overlapped, count, 0, 0]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_INCOMPLETE);

    assert_eq!(guest.on(THREAD_B).call("CancelIo", &[server]), 1);
    assert_eq!(
        guest
            .on(THREAD_A)
            .call("GetOverlappedResult", &[server, overlapped, count, 0]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_INCOMPLETE);

    assert_eq!(guest.call("CancelIoEx", &[server, overlapped]), 1);
    assert_eq!(
        guest.call("GetOverlappedResult", &[server, overlapped, count, 0]),
        0
    );
    assert_eq!(guest.error(), ERROR_OPERATION_ABORTED);
    assert_eq!(guest.u32_at(count), 0);
    assert_eq!(guest.u64_at(overlapped), STATUS_CANCELLED);
    assert_eq!(guest.u64_at(overlapped + 8), 0);

    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn overlapped_connect_pends_until_a_client_opens_the_pipe() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let name = wide(
        &mut guest,
        SCRATCH + 0x700,
        r"\\.\pipe\xenora-async-connect",
    );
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
    let overlapped = SCRATCH + 0x100;
    let count = SCRATCH + 0x180;
    zero_overlapped(&mut guest, overlapped);

    assert_eq!(guest.call("ConnectNamedPipe", &[server, overlapped]), 0);
    assert_eq!(guest.error(), ERROR_IO_PENDING);
    assert_eq!(guest.u64_at(overlapped), STATUS_PENDING);
    let client = guest.call(
        "CreateFileW",
        &[name, 0xC000_0000, 0, 0, 3, FILE_FLAG_OVERLAPPED, 0],
    );
    assert_ne!(client, u64::MAX);

    let report = guest.scheduled(
        "GetOverlappedResult",
        &[server, overlapped, count, 0],
        1,
        1_000,
    );
    assert_eq!(report.main.get(Register::Rax), 1);
    assert_eq!(guest.u32_at(count), 0);
    assert_eq!(guest.u64_at(overlapped), 0);

    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn pipe_completion_posts_iocp_unless_the_overlapped_event_low_bit_is_set() {
    let mut guest = Guest::new(IMPORTS, &[]);
    let (server, client) = overlapped_pipe(&mut guest, r"\\.\pipe\xenora-async-iocp");
    let port = guest.call("CreateIoCompletionPort", &[server, 0, 0x5A5A, 0]);
    assert_ne!(port, 0);
    assert_ne!(port, u64::MAX);
    let overlapped = SCRATCH + 0x100;
    let count = SCRATCH + 0x180;
    let packet = SCRATCH + 0x200;
    zero_overlapped(&mut guest, overlapped);
    guest.memory.write_bytes(BUFFER, b"iocp").unwrap();

    assert_eq!(
        guest.call("WriteFile", &[server, BUFFER, 4, count, overlapped]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_PENDING);
    let report = guest.scheduled(
        "GetQueuedCompletionStatus",
        &[port, packet, packet + 8, packet + 16, 0],
        1,
        1_000,
    );
    assert_eq!(report.main.get(Register::Rax), 1);
    assert_eq!(guest.u32_at(packet), 4);
    assert_eq!(guest.u64_at(packet + 8), 0x5A5A);
    assert_eq!(guest.u64_at(packet + 16), overlapped);

    let event = guest.call("CreateEventW", &[0, 0, 0, 0]);
    assert_ne!(event, 0);
    let suppressed = SCRATCH + 0x120;
    zero_overlapped(&mut guest, suppressed);
    guest.memory.write_u64(suppressed + 24, event | 1).unwrap();
    assert_eq!(
        guest.call("WriteFile", &[server, BUFFER, 4, count, suppressed]),
        0
    );
    assert_eq!(guest.error(), ERROR_IO_PENDING);
    let report = guest.scheduled(
        "GetOverlappedResult",
        &[server, suppressed, count, 0],
        1,
        1_000,
    );
    assert_eq!(report.main.get(Register::Rax), 1);
    assert_eq!(guest.u32_at(count), 4);
    assert_eq!(
        guest.call(
            "GetQueuedCompletionStatus",
            &[port, packet, packet + 8, packet + 16, 0]
        ),
        0
    );
    assert_eq!(guest.error(), 258);

    assert_eq!(guest.call("CloseHandle", &[event]), 1);
    assert_eq!(guest.call("CloseHandle", &[port]), 1);
    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}

#[test]
fn file_ex_completion_routines_complete_pipe_operations_at_alertable_waits() {
    let bytes_out = SCRATCH + 0x380;
    let overlapped_out = SCRATCH + 0x388;
    let mut callback = vec![0x48, 0xB8];
    callback.extend(bytes_out.to_le_bytes());
    callback.extend([0x48, 0x89, 0x10, 0x48, 0xB8]);
    callback.extend(overlapped_out.to_le_bytes());
    callback.extend([0x4C, 0x89, 0x00, 0xC3]);
    let mut guest = Guest::new(IMPORTS, &[callback]);
    let (server, client) = overlapped_pipe(&mut guest, r"\\.\pipe\xenora-file-ex");
    let overlapped = SCRATCH + 0x100;
    let count = SCRATCH + 0x180;
    zero_overlapped(&mut guest, overlapped);
    guest.memory.write_bytes(BUFFER, b"abc").unwrap();

    assert_eq!(
        guest.call("WriteFileEx", &[server, BUFFER, 3, overlapped, routine(0)]),
        1
    );
    assert_eq!(guest.u64_at(overlapped), STATUS_PENDING);
    let report = guest.scheduled("SleepEx", &[0, 1], 1, 2_000);
    assert_eq!(report.main.get(Register::Rax), 0xC0);
    assert_eq!(guest.u64_at(bytes_out), 3);
    assert_eq!(guest.u64_at(overlapped_out), overlapped);
    assert_eq!(guest.u64_at(overlapped), 0);
    assert_eq!(guest.u64_at(overlapped + 8), 3);
    assert_eq!(
        guest.call("ReadFile", &[client, BUFFER + 8, 8, count, 0]),
        1
    );
    assert_eq!(guest.u32_at(count), 3);
    let mut echoed = [0; 3];
    guest.memory.read_bytes(BUFFER + 8, &mut echoed).unwrap();
    assert_eq!(&echoed, b"abc");

    guest.memory.write_bytes(BUFFER, b"xy").unwrap();
    assert_eq!(guest.call("WriteFile", &[client, BUFFER, 2, count, 0]), 1);
    zero_overlapped(&mut guest, overlapped);
    assert_eq!(
        guest.call(
            "ReadFileEx",
            &[server, BUFFER + 16, 4, overlapped, routine(0)]
        ),
        1
    );
    let report = guest.scheduled("SleepEx", &[0, 1], 1, 2_000);
    assert_eq!(report.main.get(Register::Rax), 0xC0);
    assert_eq!(guest.u64_at(bytes_out), 2);
    assert_eq!(guest.u64_at(overlapped_out), overlapped);
    guest
        .memory
        .read_bytes(BUFFER + 16, &mut echoed[..2])
        .unwrap();
    assert_eq!(&echoed[..2], b"xy");

    assert_eq!(guest.call("CloseHandle", &[client]), 1);
    assert_eq!(guest.call("CloseHandle", &[server]), 1);
}
