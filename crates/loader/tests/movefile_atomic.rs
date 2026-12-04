// SPDX-License-Identifier: GPL-3.0-or-later

//! `MoveFileEx` replacement preserves the destination on every refusal (#1477).
//!
//! The expected results come from the public contract on Microsoft Learn,
//! "MoveFileExW function (winbase.h)": a failed call returns zero and changes
//! nothing, `MOVEFILE_REPLACE_EXISTING` replaces an existing *file* target, and
//! an existing directory target is an error rather than a removal. The bytes
//! and times below are written by the test itself; nothing is read back from
//! the implementation to form an expectation.
//!
//! Each case is guest-observable: the guest creates the files through
//! `CreateFileW`/`WriteFile`, calls the real `MoveFileEx` service, and reads
//! the surviving bytes back through `ReadFile`.

mod support;

use support::*;

const KERNEL32: &str = "kernel32.dll";
const API_SET_FILE_L2: &str = "api-ms-win-core-file-l2-1-0.dll";

const GENERIC_READ: u64 = 0x8000_0000;
const GENERIC_WRITE: u64 = 0x4000_0000;
const CREATE_ALWAYS: u64 = 2;
const OPEN_EXISTING: u64 = 3;
const INVALID_HANDLE: u64 = u64::MAX;
const MOVEFILE_REPLACE_EXISTING: u64 = 1;

const ERROR_FILE_NOT_FOUND: u64 = 2;
const ERROR_ACCESS_DENIED: u64 = 5;
const ERROR_SHARING_VIOLATION: u64 = 32;
const ERROR_ALREADY_EXISTS: u64 = 183;

const IMPORTS: &[(&str, &str)] = &[
    (KERNEL32, "CreateFileW"),
    (KERNEL32, "ReadFile"),
    (KERNEL32, "WriteFile"),
    (KERNEL32, "CloseHandle"),
    (KERNEL32, "MoveFileExW"),
    (KERNEL32, "MoveFileExA"),
    (KERNEL32, "CreateDirectoryW"),
    (KERNEL32, "GetLastError"),
    (KERNEL32, "SetFileTime"),
    (KERNEL32, "GetFileTime"),
];

const ALIAS_IMPORTS: &[(&str, &str)] = &[
    (API_SET_FILE_L2, "MoveFileExW"),
    (KERNEL32, "CreateFileW"),
    (KERNEL32, "ReadFile"),
    (KERNEL32, "WriteFile"),
    (KERNEL32, "CloseHandle"),
    (KERNEL32, "GetLastError"),
];

// Scratch layout: two path buffers, a transfer buffer, a count and a time
// slot. Every buffer is inside the harness's 0x1000-byte scratch region.
const PATH_SOURCE: u64 = SCRATCH;
const PATH_TARGET: u64 = SCRATCH + 0x100;
const BUFFER: u64 = SCRATCH + 0x400;
const COUNT: u64 = SCRATCH + 0x800;
const TIME_SLOT: u64 = SCRATCH + 0x900;

fn guest() -> Guest {
    Guest::new(IMPORTS, &[])
}

fn wide_path(guest: &mut Guest, at: u64, text: &str) -> u64 {
    let units: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    guest.memory.write_bytes(at, &units).unwrap();
    at
}

fn narrow_path(guest: &mut Guest, at: u64, text: &str) -> u64 {
    guest.memory.write_bytes(at, text.as_bytes()).unwrap();
    guest.memory.write_u8(at + text.len() as u64, 0).unwrap();
    at
}

fn create_file(guest: &mut Guest, path: u64, access: u64, disposition: u64, share: u64) -> u64 {
    guest.call("CreateFileW", &[path, access, share, 0, disposition, 0, 0])
}

fn write_file(guest: &mut Guest, name: &str, bytes: &[u8]) {
    let path = wide_path(guest, PATH_SOURCE, name);
    let handle = create_file(guest, path, GENERIC_WRITE, CREATE_ALWAYS, 3);
    assert_ne!(handle, INVALID_HANDLE, "create {name}");
    guest.memory.write_bytes(BUFFER, bytes).unwrap();
    let count = bytes.len() as u64;
    assert_eq!(
        guest.call("WriteFile", &[handle, BUFFER, count, COUNT, 0]),
        1
    );
    assert_eq!(u64::from(guest.u32_at(COUNT)), count);
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);
}

fn read_file(guest: &mut Guest, name: &str) -> Vec<u8> {
    let path = wide_path(guest, PATH_SOURCE, name);
    let handle = create_file(guest, path, GENERIC_READ, OPEN_EXISTING, 3);
    assert_ne!(handle, INVALID_HANDLE, "open {name}");
    assert_eq!(guest.call("ReadFile", &[handle, BUFFER, 256, COUNT, 0]), 1);
    let count = guest.u32_at(COUNT) as usize;
    let mut bytes = vec![0; count];
    guest.memory.read_bytes(BUFFER, &mut bytes).unwrap();
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);
    bytes
}

fn move_ex(guest: &mut Guest, source: &str, target: &str, flags: u64) -> u64 {
    let source = wide_path(guest, PATH_SOURCE, source);
    let target = wide_path(guest, PATH_TARGET, target);
    guest.call("MoveFileExW", &[source, target, flags])
}

fn move_ex_narrow(guest: &mut Guest, source: &str, target: &str) -> u64 {
    let source = narrow_path(guest, PATH_SOURCE, source);
    let target = narrow_path(guest, PATH_TARGET, target);
    guest.call("MoveFileExA", &[source, target, MOVEFILE_REPLACE_EXISTING])
}

#[test]
fn a_missing_source_leaves_the_destination_untouched() {
    let mut guest = guest();
    write_file(&mut guest, "keep.txt", b"four");
    assert_eq!(
        move_ex(
            &mut guest,
            "absent.txt",
            "keep.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        0
    );
    assert_eq!(guest.error(), ERROR_FILE_NOT_FOUND);
    assert_eq!(read_file(&mut guest, "keep.txt"), b"four");
}

#[test]
fn an_open_source_keeps_both_paths() {
    let mut guest = guest();
    write_file(&mut guest, "source.txt", b"new");
    write_file(&mut guest, "target.txt", b"old");
    let path = wide_path(&mut guest, PATH_SOURCE, "source.txt");
    let handle = create_file(&mut guest, path, GENERIC_READ, OPEN_EXISTING, 0);
    assert_ne!(handle, INVALID_HANDLE);
    assert_eq!(
        move_ex(
            &mut guest,
            "source.txt",
            "target.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        0
    );
    assert_eq!(guest.error(), ERROR_SHARING_VIOLATION);
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);
    // Neither name moved: the source keeps its bytes and the destination its.
    assert_eq!(read_file(&mut guest, "source.txt"), b"new");
    assert_eq!(read_file(&mut guest, "target.txt"), b"old");
}

#[test]
fn an_open_destination_keeps_its_bytes() {
    let mut guest = guest();
    write_file(&mut guest, "source.txt", b"new");
    write_file(&mut guest, "target.txt", b"old");
    let path = wide_path(&mut guest, PATH_TARGET, "target.txt");
    let handle = create_file(&mut guest, path, GENERIC_READ, OPEN_EXISTING, 0);
    assert_ne!(handle, INVALID_HANDLE);
    assert_eq!(
        move_ex(
            &mut guest,
            "source.txt",
            "target.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        0
    );
    assert_eq!(guest.error(), ERROR_SHARING_VIOLATION);
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);
    assert_eq!(read_file(&mut guest, "target.txt"), b"old");
    assert_eq!(read_file(&mut guest, "source.txt"), b"new");
}

#[test]
fn a_directory_destination_is_refused_and_survives() {
    let mut guest = guest();
    write_file(&mut guest, "source.txt", b"new");
    let folder = wide_path(&mut guest, PATH_TARGET, "C:\\folder");
    assert_eq!(guest.call("CreateDirectoryW", &[folder, 0]), 1);
    let source = wide_path(&mut guest, PATH_SOURCE, "source.txt");
    assert_eq!(
        guest.call("MoveFileExW", &[source, folder, MOVEFILE_REPLACE_EXISTING]),
        0
    );
    assert_eq!(guest.error(), ERROR_ACCESS_DENIED);
    // The directory is still there, so creating it again reports that.
    let folder = wide_path(&mut guest, PATH_TARGET, "C:\\folder");
    assert_eq!(guest.call("CreateDirectoryW", &[folder, 0]), 0);
    assert_eq!(guest.error(), ERROR_ALREADY_EXISTS);
    assert_eq!(read_file(&mut guest, "source.txt"), b"new");
}

#[test]
fn a_move_without_replacement_leaves_an_existing_target_alone() {
    let mut guest = guest();
    write_file(&mut guest, "source.txt", b"new");
    write_file(&mut guest, "target.txt", b"old");
    assert_eq!(move_ex(&mut guest, "source.txt", "target.txt", 0), 0);
    assert_eq!(guest.error(), ERROR_ALREADY_EXISTS);
    assert_eq!(read_file(&mut guest, "target.txt"), b"old");
    assert_eq!(read_file(&mut guest, "source.txt"), b"new");
}

#[test]
fn a_successful_replacement_moves_bytes_and_metadata() {
    let mut guest = guest();
    write_file(&mut guest, "source.bin", b"new");
    // Stamp a recognisable write time on the source through SetFileTime.
    let path = wide_path(&mut guest, PATH_SOURCE, "source.bin");
    let handle = create_file(&mut guest, path, GENERIC_WRITE, OPEN_EXISTING, 3);
    assert_ne!(handle, INVALID_HANDLE);
    let stamp: u64 = 0x01D0_0000_0000_0ABC;
    guest.memory.write_u64(TIME_SLOT, stamp).unwrap();
    assert_eq!(
        guest.call("SetFileTime", &[handle, 0, 0, TIME_SLOT]),
        1,
        "set the source write time"
    );
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);

    write_file(&mut guest, "target.bin", b"old");
    assert_eq!(
        move_ex(
            &mut guest,
            "source.bin",
            "target.bin",
            MOVEFILE_REPLACE_EXISTING
        ),
        1
    );
    assert_eq!(read_file(&mut guest, "target.bin"), b"new");

    // The rename carries the source's write time to the destination.
    let path = wide_path(&mut guest, PATH_TARGET, "target.bin");
    let handle = create_file(&mut guest, path, GENERIC_READ, OPEN_EXISTING, 3);
    assert_ne!(handle, INVALID_HANDLE);
    assert_eq!(guest.call("GetFileTime", &[handle, 0, 0, TIME_SLOT]), 1);
    assert_eq!(guest.u64_at(TIME_SLOT), stamp);
    assert_eq!(guest.call("CloseHandle", &[handle]), 1);

    // The source name is gone.
    let path = wide_path(&mut guest, PATH_SOURCE, "source.bin");
    assert_eq!(
        create_file(&mut guest, path, GENERIC_READ, OPEN_EXISTING, 3),
        INVALID_HANDLE
    );
    assert_eq!(guest.error(), ERROR_FILE_NOT_FOUND);
}

#[test]
fn a_same_name_replacement_never_destroys_the_file() {
    // Microsoft documents no separate same-name rule for MoveFileEx. The
    // documented postcondition is that the file exists at the requested name;
    // keeping the entry is the only outcome that satisfies it.
    let mut guest = guest();
    write_file(&mut guest, "same.txt", b"data");
    assert_eq!(
        move_ex(
            &mut guest,
            "same.txt",
            "same.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        1
    );
    assert_eq!(read_file(&mut guest, "same.txt"), b"data");
}

#[test]
fn the_api_set_alias_replaces_and_preserves() {
    let mut guest = Guest::new(ALIAS_IMPORTS, &[]);
    write_file(&mut guest, "keep.txt", b"four");
    assert_eq!(
        move_ex(
            &mut guest,
            "absent.txt",
            "keep.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        0
    );
    assert_eq!(guest.error(), ERROR_FILE_NOT_FOUND);
    assert_eq!(read_file(&mut guest, "keep.txt"), b"four");

    write_file(&mut guest, "source.txt", b"new");
    assert_eq!(
        move_ex(
            &mut guest,
            "source.txt",
            "keep.txt",
            MOVEFILE_REPLACE_EXISTING
        ),
        1
    );
    assert_eq!(read_file(&mut guest, "keep.txt"), b"new");
}

#[test]
fn the_ansi_wrapper_preserves_and_replaces() {
    let mut guest = guest();
    write_file(&mut guest, "keep.txt", b"four");
    assert_eq!(move_ex_narrow(&mut guest, "absent.txt", "keep.txt"), 0);
    assert_eq!(guest.error(), ERROR_FILE_NOT_FOUND);
    assert_eq!(read_file(&mut guest, "keep.txt"), b"four");

    write_file(&mut guest, "source.txt", b"new");
    assert_eq!(move_ex_narrow(&mut guest, "source.txt", "keep.txt"), 1);
    assert_eq!(read_file(&mut guest, "keep.txt"), b"new");
}
