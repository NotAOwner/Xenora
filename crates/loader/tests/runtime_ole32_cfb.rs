// SPDX-License-Identifier: GPL-3.0-or-later

//! PE-bound native DBT checks of the structured storage service registry and
//! its Win64 COM method contracts. Slot indices follow Microsoft's objidl.h.

mod support;
use support::{Guest, SCRATCH, STACK_TOP, routine};
use xenora_loader::cpu::{ExitReason, Register};

const OLE: &str = "ole32.dll";
const IMPORTS: &[(&str, &str)] = &[
    (OLE, "StgCreateDocfile"),
    (OLE, "StgOpenStorage"),
    (OLE, "StgCreateStorageEx"),
    (OLE, "StgOpenStorageEx"),
    (OLE, "StgIsStorageFile"),
    (OLE, "StgIsStorageILockBytes"),
    (OLE, "StgCreateDocfileOnILockBytes"),
    (OLE, "StgOpenStorageOnILockBytes"),
    (OLE, "CreateILockBytesOnHGlobal"),
    (OLE, "GetHGlobalFromILockBytes"),
    (OLE, "ReadClassStg"),
    (OLE, "WriteClassStg"),
    (OLE, "ReadFmtUserTypeStg"),
    (OLE, "WriteFmtUserTypeStg"),
    (OLE, "StgSetTimes"),
    (OLE, "CoTaskMemFree"),
];

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOINTERFACE: u64 = 0x8000_4002;
const STG_E_FILENOTFOUND: u64 = 0x8003_0002;
const STG_E_ACCESSDENIED: u64 = 0x8003_0005;
const STG_E_FILEALREADYEXISTS: u64 = 0x8003_0050;
const STG_E_INVALIDHEADER: u64 = 0x8003_00fb;
const STG_E_INVALIDNAME: u64 = 0x8003_00fc;
const STG_E_REVERTED: u64 = 0x8003_0102;
const STGM_READWRITE_EXCLUSIVE: u64 = 0x12;
const STGM_READ_EXCLUSIVE: u64 = 0x10;
const STGM_TRANSACTED: u64 = 0x10000;
const STGM_CREATE: u64 = 0x1000;
const OUT: u64 = SCRATCH + 0x40;
const COUNT: u64 = SCRATCH + 0x48;
const PATH: u64 = SCRATCH + 0x100;
const NAME: u64 = SCRATCH + 0x200;
const OTHER: u64 = SCRATCH + 0x280;
const GUID: u64 = SCRATCH + 0x300;
const DATA: u64 = SCRATCH + 0x400;
const STAT: u64 = SCRATCH + 0x500;
const STAT_SIZE: u64 = 80;
const CLASS_ID: [u8; 16] = [
    0x1a, 0x2b, 0x3c, 0x4d, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
];

fn iid(first: u32) -> [u8; 16] {
    let mut value = [0; 16];
    value[..4].copy_from_slice(&first.to_le_bytes());
    value[8] = 0xc0;
    value[15] = 0x46;
    value
}

fn wide(guest: &mut Guest, address: u64, value: &str) {
    for (index, unit) in value.encode_utf16().chain([0]).enumerate() {
        guest
            .memory
            .write_u16(address + index as u64 * 2, unit)
            .unwrap();
    }
}
fn read_wide(guest: &Guest, address: u64) -> String {
    let units: Vec<_> = (0..32)
        .map(|index| guest.u16_at(address + index * 2))
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16(&units).unwrap()
}
fn bytes(guest: &Guest, address: u64, count: usize) -> Vec<u8> {
    let mut value = vec![0; count];
    guest.memory.read_bytes(address, &mut value).unwrap();
    value
}
fn routines() -> Vec<Vec<u8>> {
    (0..18u32)
        .map(|slot| {
            let mut code = Vec::new();
            for (prefix, modrm, index) in [
                (0x48, 0x0c, 0),
                (0x48, 0x14, 1),
                (0x4c, 0x04, 2),
                (0x4c, 0x0c, 3),
            ] {
                code.extend([prefix, 0x8b, modrm, 0x25]); // mov argument register,[absolute address]
                code.extend(((SCRATCH + 8 * index) as u32).to_le_bytes());
            }
            code.extend([0x48, 0x8b, 0x01]); // mov rax,[rcx]
            code.extend([0xff, 0x90]); // call [rax+disp32]
            code.extend((slot * 8).to_le_bytes());
            code.push(0xf4);
            code
        })
        .collect()
}
fn invoke(guest: &mut Guest, object: u64, slot: usize, args: &[u64]) -> u64 {
    for (index, value) in std::iter::once(object)
        .chain(args.iter().copied())
        .chain(std::iter::repeat(0))
        .take(8)
        .enumerate()
    {
        let address = if index < 4 {
            SCRATCH + index as u64 * 8
        } else {
            STACK_TOP + 32 + (index as u64 - 4) * 8
        };
        guest.memory.write_u64(address, value).unwrap();
    }
    let (cpu, exit) = guest.execute(routine(slot), 1000);
    assert_eq!(exit, ExitReason::Halt, "slot {slot}");
    assert_eq!(cpu.get(Register::Rsp), STACK_TOP);
    cpu.get(Register::Rax)
}
fn result_object(guest: &Guest, slots: usize) -> u64 {
    let object = guest.u64_at(OUT);
    assert_ne!(object, 0);
    let vtable = guest.u64_at(object);
    assert_ne!(vtable, 0);
    for slot in 0..slots {
        assert_ne!(guest.u64_at(vtable + slot as u64 * 8), 0, "slot {slot}");
    }
    object
}
fn check_identity(guest: &mut Guest, object: u64, supported: u32) {
    for id in [0, supported] {
        guest.memory.write_bytes(GUID, &iid(id)).unwrap();
        assert_eq!(invoke(guest, object, 0, &[GUID, OUT]), S_OK);
        assert_eq!(guest.u64_at(OUT), object);
        assert_eq!(invoke(guest, object, 2, &[]), 1);
    }
    guest.memory.write_bytes(GUID, &[0xfe; 16]).unwrap();
    guest.memory.write_u64(OUT, u64::MAX).unwrap();
    assert_eq!(invoke(guest, object, 0, &[GUID, OUT]), E_NOINTERFACE);
    assert_eq!(guest.u64_at(OUT), 0);
    assert_eq!(invoke(guest, object, 1, &[]), 2);
    assert_eq!(invoke(guest, object, 2, &[]), 1);
}
fn new_storage(guest: &mut Guest, parent: u64, name: &str) -> u64 {
    wide(guest, NAME, name);
    assert_eq!(
        invoke(
            guest,
            parent,
            5,
            &[NAME, STGM_READWRITE_EXCLUSIVE, 0, 0, OUT]
        ),
        S_OK
    );
    result_object(guest, 18)
}
fn new_stream(guest: &mut Guest, parent: u64, name: &str) -> u64 {
    wide(guest, NAME, name);
    assert_eq!(
        invoke(
            guest,
            parent,
            3,
            &[NAME, STGM_READWRITE_EXCLUSIVE, 0, 0, OUT]
        ),
        S_OK
    );
    result_object(guest, 14)
}
fn open_stream(guest: &mut Guest, parent: u64, name: &str, mode: u64) -> u64 {
    wide(guest, NAME, name);
    assert_eq!(invoke(guest, parent, 4, &[NAME, 0, mode, 0, OUT]), S_OK);
    result_object(guest, 14)
}
fn release(guest: &mut Guest, object: u64) {
    assert_eq!(invoke(guest, object, 2, &[]), 0);
}

#[test]
fn structured_storage_registry_and_com_contracts() {
    let mut guest = Guest::new(IMPORTS, &routines());
    wide(&mut guest, PATH, "C:\\compound-runtime.cfb");
    assert_eq!(
        guest.call("StgOpenStorage", &[PATH, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]),
        STG_E_FILENOTFOUND
    );
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
    let storage = result_object(&guest, 18);
    check_identity(&mut guest, storage, 0x0b);
    let child = new_storage(&mut guest, storage, "Sub");
    let destination = new_storage(&mut guest, storage, "Dst");
    let stream = new_stream(&mut guest, child, "Écho");
    check_identity(&mut guest, stream, 0x0c);
    wide(&mut guest, NAME, "écho");
    guest.memory.write_u64(OUT, u64::MAX).unwrap();
    assert_eq!(
        invoke(
            &mut guest,
            child,
            4,
            &[NAME, 0, STGM_READ_EXCLUSIVE, 0, OUT]
        ),
        STG_E_ACCESSDENIED
    );
    assert_eq!(guest.u64_at(OUT), 0);
    wide(&mut guest, NAME, "éCHO");
    assert_eq!(
        invoke(
            &mut guest,
            child,
            3,
            &[NAME, STGM_READWRITE_EXCLUSIVE, 0, 0, OUT]
        ),
        STG_E_FILEALREADYEXISTS
    );
    wide(&mut guest, NAME, "a!b");
    assert_eq!(
        invoke(
            &mut guest,
            child,
            3,
            &[NAME, STGM_READWRITE_EXCLUSIVE, 0, 0, OUT]
        ),
        STG_E_INVALIDNAME
    );
    wide(&mut guest, NAME, &"a".repeat(32));
    assert_eq!(
        invoke(
            &mut guest,
            child,
            3,
            &[NAME, STGM_READWRITE_EXCLUSIVE, 0, 0, OUT]
        ),
        STG_E_INVALIDNAME
    );
    guest.memory.write_bytes(DATA, b"abcdefgh").unwrap();
    assert_eq!(invoke(&mut guest, stream, 4, &[DATA, 8, COUNT]), S_OK);
    assert_eq!(guest.u32_at(COUNT), 8);
    assert_eq!(invoke(&mut guest, stream, 5, &[4094, 0, OUT]), S_OK);
    assert_eq!(guest.u64_at(OUT), 4094);
    assert_eq!(invoke(&mut guest, stream, 4, &[DATA, 8, COUNT]), S_OK);
    assert_eq!(invoke(&mut guest, stream, 12, &[STAT, 1]), S_OK);
    assert_eq!(guest.u32_at(STAT + 8), 2); // STGTY_STREAM
    assert_eq!(guest.u64_at(STAT + 16), 4102);
    assert_eq!(invoke(&mut guest, stream, 6, &[4095]), S_OK);
    assert_eq!(invoke(&mut guest, stream, 5, &[0, 0, 0]), S_OK);
    assert_eq!(invoke(&mut guest, stream, 13, &[OUT]), S_OK);
    let clone = result_object(&guest, 14);
    assert_eq!(invoke(&mut guest, clone, 5, &[2, 0, 0]), S_OK);
    assert_eq!(invoke(&mut guest, clone, 3, &[DATA, 4, COUNT]), S_OK);
    assert_eq!(guest.u32_at(COUNT), 4);
    assert_eq!(bytes(&guest, DATA, 4), b"cdef");
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 4, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 4), b"abcd");
    release(&mut guest, clone);
    release(&mut guest, stream);

    // Copy an entire hierarchy with the documented exclusion arguments empty.
    assert_eq!(invoke(&mut guest, child, 7, &[0, 0, 0, destination]), S_OK);
    let copy = open_stream(&mut guest, destination, "écho", STGM_READ_EXCLUSIVE);
    assert_eq!(
        invoke(&mut guest, copy, 4, &[DATA, 1, COUNT]),
        STG_E_ACCESSDENIED
    );
    assert_eq!(invoke(&mut guest, copy, 5, &[4093, 0, 0]), S_OK);
    assert_eq!(invoke(&mut guest, copy, 3, &[DATA, 4, COUNT]), S_FALSE);
    assert_eq!(guest.u32_at(COUNT), 2);
    assert_eq!(bytes(&guest, DATA, 2), [0, b'a']);
    let transfer = new_stream(&mut guest, child, "Transfer");
    assert_eq!(invoke(&mut guest, copy, 5, &[0, 0, 0]), S_OK);
    assert_eq!(
        invoke(&mut guest, copy, 7, &[transfer, 8, OUT, COUNT]),
        S_OK
    );
    assert_eq!(guest.u64_at(OUT), 8);
    assert_eq!(guest.u64_at(COUNT), 8);
    assert_eq!(invoke(&mut guest, transfer, 5, &[0, 0, 0]), S_OK);
    assert_eq!(invoke(&mut guest, transfer, 3, &[DATA, 8, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 8), b"abcdefgh");
    release(&mut guest, transfer);
    release(&mut guest, copy);
    wide(&mut guest, NAME, "Écho");
    wide(&mut guest, OTHER, "écho");
    assert_eq!(
        invoke(&mut guest, child, 8, &[NAME, child, OTHER, 0]),
        STG_E_ACCESSDENIED
    );
    wide(&mut guest, OTHER, "Renamed");
    assert_eq!(
        invoke(&mut guest, child, 8, &[NAME, destination, OTHER, 0]),
        S_OK
    ); // STGMOVE_MOVE
    assert_eq!(
        invoke(
            &mut guest,
            child,
            4,
            &[NAME, 0, STGM_READ_EXCLUSIVE, 0, OUT]
        ),
        STG_E_FILENOTFOUND
    );
    assert_eq!(
        invoke(&mut guest, destination, 13, &[OTHER, NAME]),
        STG_E_FILEALREADYEXISTS
    );
    assert_eq!(invoke(&mut guest, destination, 12, &[NAME]), S_OK);
    assert_eq!(invoke(&mut guest, destination, 13, &[OTHER, NAME]), S_OK);

    guest.memory.write_bytes(GUID, &CLASS_ID).unwrap();
    assert_eq!(guest.call("WriteClassStg", &[destination, GUID]), S_OK);
    guest.memory.write_bytes(GUID, &[0; 16]).unwrap();
    assert_eq!(guest.call("ReadClassStg", &[destination, GUID]), S_OK);
    assert_eq!(bytes(&guest, GUID, 16), CLASS_ID);
    assert_eq!(invoke(&mut guest, destination, 16, &[0x124, 0x1ff]), S_OK);
    wide(&mut guest, OTHER, "Widget");
    assert_eq!(
        guest.call("WriteFmtUserTypeStg", &[destination, 8, OTHER]),
        S_OK
    );
    assert_eq!(
        guest.call("ReadFmtUserTypeStg", &[destination, COUNT, OUT]),
        S_OK
    );
    assert_eq!(guest.u32_at(COUNT) & 0xffff, 8);
    let user_type = guest.u64_at(OUT);
    assert_eq!(read_wide(&guest, user_type), "Widget");
    guest.call("CoTaskMemFree", &[user_type]);
    guest.memory.write_u64(DATA, 5678).unwrap();
    guest.memory.write_u64(DATA + 8, 6789).unwrap();
    wide(&mut guest, NAME, "Dst");
    assert_eq!(
        invoke(&mut guest, storage, 14, &[NAME, DATA, 0, DATA + 8]),
        S_OK
    );
    assert_eq!(invoke(&mut guest, destination, 17, &[STAT, 0]), S_OK);
    assert_eq!(guest.u32_at(STAT + 8), 1); // STGTY_STORAGE
    assert_eq!(bytes(&guest, STAT + 56, 16), CLASS_ID);
    assert_eq!(guest.u32_at(STAT + 72), 0x124);
    assert_eq!(guest.u64_at(STAT + 24), 6789);
    assert_eq!(guest.u64_at(STAT + 32), 5678);
    let allocated_name = guest.u64_at(STAT);
    assert_eq!(read_wide(&guest, allocated_name), "Dst");
    guest.call("CoTaskMemFree", &[allocated_name]);

    assert_eq!(invoke(&mut guest, storage, 11, &[0, 0, 0, OUT]), S_OK);
    let enumerator = result_object(&guest, 7);
    check_identity(&mut guest, enumerator, 0x0d);
    assert_eq!(invoke(&mut guest, enumerator, 3, &[2, STAT, COUNT]), S_OK);
    assert_eq!(guest.u32_at(COUNT), 2);
    for (index, expected) in ["Dst", "Sub"].iter().enumerate() {
        let entry = STAT + index as u64 * STAT_SIZE;
        assert_eq!(guest.u32_at(entry + 8), 1);
        let allocated_name = guest.u64_at(entry);
        assert_eq!(read_wide(&guest, allocated_name), *expected);
        guest.call("CoTaskMemFree", &[allocated_name]);
    }
    assert_eq!(
        invoke(&mut guest, enumerator, 3, &[1, STAT, COUNT]),
        S_FALSE
    );
    assert_eq!(guest.u32_at(COUNT), 0);
    assert_eq!(invoke(&mut guest, enumerator, 5, &[]), S_OK);
    assert_eq!(invoke(&mut guest, enumerator, 4, &[1]), S_OK);
    assert_eq!(invoke(&mut guest, enumerator, 6, &[OUT]), S_OK);
    let enum_clone = result_object(&guest, 7);
    assert_eq!(invoke(&mut guest, enum_clone, 3, &[1, STAT, 0]), S_OK);
    let allocated_name = guest.u64_at(STAT);
    assert_eq!(read_wide(&guest, allocated_name), "Sub");
    guest.call("CoTaskMemFree", &[allocated_name]);
    release(&mut guest, enum_clone);
    release(&mut guest, enumerator);
    release(&mut guest, child);
    release(&mut guest, destination);
    assert_eq!(invoke(&mut guest, storage, 9, &[0]), S_OK);
    release(&mut guest, storage);
    assert_eq!(guest.call("StgIsStorageFile", &[PATH]), S_OK);
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        STG_E_FILEALREADYEXISTS
    );
    assert_eq!(
        guest.call("StgOpenStorage", &[PATH, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]),
        S_OK
    );
    let reopened = result_object(&guest, 18);
    wide(&mut guest, NAME, "DST");
    assert_eq!(
        invoke(
            &mut guest,
            reopened,
            6,
            &[NAME, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]
        ),
        S_OK
    );
    let destination = result_object(&guest, 18);
    let stream = open_stream(&mut guest, destination, "ÉCHO", STGM_READ_EXCLUSIVE);
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 8, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 8), b"abcdefgh");
    release(&mut guest, stream);
    release(&mut guest, destination);
    release(&mut guest, reopened);
    wide(&mut guest, PATH, "Z:\\invalid-drive.cfb");
    assert_ne!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
}

#[test]
fn transacted_version_four_storage_and_class_times() {
    let mut guest = Guest::new(IMPORTS, &routines());
    wide(&mut guest, PATH, "C:\\compound-transaction.cfb");
    guest.memory.write_bytes(GUID, &iid(0x0b)).unwrap();
    // STGOPTIONS version 1, 4096-byte sectors. Win64 pointer is at +8.
    guest
        .memory
        .write_bytes(DATA, &[1, 0, 0, 0, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    let mode = STGM_READWRITE_EXCLUSIVE | STGM_TRANSACTED | STGM_CREATE;
    assert_eq!(
        guest.call(
            "StgCreateStorageEx",
            &[PATH, mode, 5, 0, DATA, 0, GUID, OUT]
        ),
        S_OK
    ); // STGFMT_DOCFILE
    let root = result_object(&guest, 18);
    let original = new_stream(&mut guest, root, "Committed");
    guest.memory.write_bytes(DATA, b"before").unwrap();
    assert_eq!(invoke(&mut guest, original, 4, &[DATA, 6, COUNT]), S_OK);
    assert_eq!(invoke(&mut guest, root, 9, &[0]), S_OK);
    assert_eq!(invoke(&mut guest, original, 5, &[0, 0, 0]), S_OK);
    guest.memory.write_bytes(DATA, b"after!").unwrap();
    assert_eq!(invoke(&mut guest, original, 4, &[DATA, 6, COUNT]), S_OK);
    let temporary = new_stream(&mut guest, root, "Temporary");
    assert_eq!(invoke(&mut guest, root, 10, &[]), S_OK);
    assert_eq!(
        invoke(&mut guest, temporary, 12, &[STAT, 1]),
        STG_E_REVERTED
    );
    assert_eq!(
        invoke(&mut guest, original, 3, &[DATA, 1, COUNT]),
        STG_E_REVERTED
    );
    release(&mut guest, temporary);
    release(&mut guest, original);
    let stream = open_stream(&mut guest, root, "Committed", STGM_READ_EXCLUSIVE);
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 6, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 6), b"before");
    release(&mut guest, stream);
    release(&mut guest, root);
    assert_eq!(guest.call("StgIsStorageFile", &[PATH]), S_OK);
    guest.memory.write_u64(DATA, 1234).unwrap();
    guest.memory.write_u64(DATA + 8, 2345).unwrap();
    assert_eq!(guest.call("StgSetTimes", &[PATH, DATA, 0, DATA + 8]), S_OK);
    guest.memory.write_bytes(GUID, &iid(0x0b)).unwrap();
    assert_eq!(
        guest.call(
            "StgOpenStorageEx",
            &[PATH, STGM_READ_EXCLUSIVE, 4, 0, 0, 0, GUID, OUT]
        ),
        S_OK
    ); // STGFMT_ANY
    let root = result_object(&guest, 18);
    assert_eq!(invoke(&mut guest, root, 17, &[STAT, 1]), S_OK);
    assert_eq!(guest.u64_at(STAT + 24), 2345);
    assert_eq!(guest.u64_at(STAT + 32), 1234);
    wide(&mut guest, NAME, "Temporary");
    assert_eq!(
        invoke(&mut guest, root, 4, &[NAME, 0, STGM_READ_EXCLUSIVE, 0, OUT]),
        STG_E_FILENOTFOUND
    );
    release(&mut guest, root);
    guest
        .memory
        .write_bytes(DATA, &[1, 0, 0, 0, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(
        guest.call(
            "StgOpenStorageEx",
            &[PATH, STGM_READ_EXCLUSIVE, 5, 0, DATA, 0, GUID, OUT]
        ),
        S_OK
    );
    assert_eq!(guest.u32_at(DATA + 4), 4096);
    let root = result_object(&guest, 18);
    release(&mut guest, root);
}

#[test]
fn lockbytes_vtable_and_compound_roundtrip() {
    let mut guest = Guest::new(IMPORTS, &routines());
    assert_eq!(guest.call("CreateILockBytesOnHGlobal", &[0, 1, OUT]), S_OK);
    let lockbytes = result_object(&guest, 10);
    check_identity(&mut guest, lockbytes, 0x0a);
    assert_eq!(
        guest.call("GetHGlobalFromILockBytes", &[lockbytes, OUT]),
        S_OK
    );
    assert_ne!(guest.u64_at(OUT), 0);
    guest.memory.write_bytes(DATA, b"xy").unwrap();
    assert_eq!(invoke(&mut guest, lockbytes, 4, &[3, DATA, 2, COUNT]), S_OK);
    assert_eq!(guest.u32_at(COUNT), 2);
    assert_eq!(invoke(&mut guest, lockbytes, 3, &[0, DATA, 5, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 5), b"\0\0\0xy");
    assert_eq!(invoke(&mut guest, lockbytes, 3, &[4, DATA, 4, COUNT]), S_OK);
    assert_eq!(guest.u32_at(COUNT), 1);
    assert_eq!(bytes(&guest, DATA, 1), b"y");
    assert_eq!(invoke(&mut guest, lockbytes, 9, &[STAT, 1]), S_OK);
    assert_eq!(guest.u32_at(STAT + 8), 3); // STGTY_LOCKBYTES
    assert_eq!(guest.u64_at(STAT + 16), 5);
    assert_eq!(
        guest.call(
            "StgOpenStorageOnILockBytes",
            &[lockbytes, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]
        ),
        STG_E_INVALIDHEADER
    );
    assert_eq!(guest.u64_at(OUT), 0);
    assert_eq!(invoke(&mut guest, lockbytes, 6, &[0]), S_OK);
    assert_eq!(invoke(&mut guest, lockbytes, 5, &[]), S_OK);
    assert_eq!(guest.call("StgIsStorageILockBytes", &[lockbytes]), S_FALSE);
    assert_eq!(
        guest.call(
            "StgCreateDocfileOnILockBytes",
            &[lockbytes, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
    let root = result_object(&guest, 18);
    let stream = new_stream(&mut guest, root, "Memory");
    guest.memory.write_bytes(DATA, b"memory image").unwrap();
    assert_eq!(invoke(&mut guest, stream, 4, &[DATA, 12, COUNT]), S_OK);
    release(&mut guest, stream);
    assert_eq!(invoke(&mut guest, root, 9, &[0]), S_OK);
    release(&mut guest, root);
    assert_eq!(guest.call("StgIsStorageILockBytes", &[lockbytes]), S_OK);
    assert_eq!(invoke(&mut guest, lockbytes, 3, &[0, DATA, 8, COUNT]), S_OK);
    assert_eq!(
        bytes(&guest, DATA, 8),
        [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]
    );
    assert_eq!(
        guest.call(
            "StgOpenStorageOnILockBytes",
            &[lockbytes, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]
        ),
        S_OK
    );
    let root = result_object(&guest, 18);
    let stream = open_stream(&mut guest, root, "Memory", STGM_READ_EXCLUSIVE);
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 12, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 12), b"memory image");
    release(&mut guest, stream);
    release(&mut guest, root);
    release(&mut guest, lockbytes);
}

#[test]
fn parent_release_and_transactional_overwrite_preserve_committed_content() {
    let mut guest = Guest::new(IMPORTS, &routines());
    wide(&mut guest, PATH, "C:\\lifetime.cfb");
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
    let root = result_object(&guest, 18);
    let parent = new_storage(&mut guest, root, "Parent");
    let stale = new_stream(&mut guest, parent, "Original");
    guest.memory.write_bytes(DATA, b"old").unwrap();
    assert_eq!(invoke(&mut guest, stale, 4, &[DATA, 3, COUNT]), S_OK);
    release(&mut guest, parent);
    release(&mut guest, root);
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[
                PATH,
                STGM_READWRITE_EXCLUSIVE | STGM_CREATE | STGM_TRANSACTED,
                0,
                OUT
            ]
        ),
        S_OK
    );
    let root = result_object(&guest, 18);
    assert_eq!(invoke(&mut guest, stale, 12, &[STAT, 1]), STG_E_REVERTED);
    let parent = new_storage(&mut guest, root, "Parent");
    assert_eq!(invoke(&mut guest, stale, 12, &[STAT, 1]), STG_E_REVERTED);
    release(&mut guest, parent);
    assert_eq!(invoke(&mut guest, root, 10, &[]), S_OK);
    release(&mut guest, root);
    release(&mut guest, stale);
    assert_eq!(
        guest.call("StgOpenStorage", &[PATH, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]),
        S_OK
    );
    let root = result_object(&guest, 18);
    wide(&mut guest, NAME, "Parent");
    assert_eq!(
        invoke(
            &mut guest,
            root,
            6,
            &[NAME, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]
        ),
        S_OK
    );
    let child = result_object(&guest, 18);
    let stream = open_stream(&mut guest, child, "Original", STGM_READ_EXCLUSIVE);
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 3, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 3), b"old");
    release(&mut guest, stream);
    release(&mut guest, child);
    release(&mut guest, root);
}

#[test]
fn enumeration_snapshot_and_root_times_revert() {
    let mut guest = Guest::new(IMPORTS, &routines());
    wide(&mut guest, PATH, "C:\\snapshot.cfb");
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE | STGM_TRANSACTED, 0, OUT]
        ),
        S_OK
    );
    let root = result_object(&guest, 18);
    let stream = new_stream(&mut guest, root, "First");
    guest.memory.write_bytes(DATA, b"abc").unwrap();
    assert_eq!(invoke(&mut guest, stream, 4, &[DATA, 3, COUNT]), S_OK);
    release(&mut guest, stream);
    assert_eq!(invoke(&mut guest, root, 9, &[0]), S_OK);
    assert_eq!(invoke(&mut guest, root, 11, &[0, 0, 0, OUT]), S_OK);
    let enumeration = result_object(&guest, 7);
    wide(&mut guest, NAME, "First");
    assert_eq!(invoke(&mut guest, root, 12, &[NAME]), S_OK);
    assert_eq!(invoke(&mut guest, enumeration, 3, &[1, STAT, COUNT]), S_OK);
    assert_eq!(guest.u64_at(STAT + 16), 3);
    let name = guest.u64_at(STAT);
    assert_eq!(read_wide(&guest, name), "First");
    guest.call("CoTaskMemFree", &[name]);
    guest.memory.write_u64(DATA, 5678).unwrap();
    guest.memory.write_u64(DATA + 8, 6789).unwrap();
    assert_eq!(invoke(&mut guest, root, 14, &[0, DATA, 0, DATA + 8]), S_OK);
    assert_eq!(invoke(&mut guest, root, 17, &[STAT, 1]), S_OK);
    assert_eq!(guest.u64_at(STAT + 32), 5678);
    assert_eq!(guest.u64_at(STAT + 24), 6789);
    assert_eq!(invoke(&mut guest, root, 10, &[]), S_OK);
    assert_eq!(invoke(&mut guest, enumeration, 5, &[]), STG_E_REVERTED);
    assert_eq!(invoke(&mut guest, root, 17, &[STAT, 1]), S_OK);
    assert_ne!(guest.u64_at(STAT + 32), 5678);
    assert_ne!(guest.u64_at(STAT + 24), 6789);
    let stream = open_stream(&mut guest, root, "First", STGM_READ_EXCLUSIVE);
    release(&mut guest, stream);
    release(&mut guest, enumeration);
    release(&mut guest, root);
}

#[test]
fn direct_cross_file_move_publishes_both_documents() {
    let mut guest = Guest::new(IMPORTS, &routines());
    wide(&mut guest, PATH, "C:\\source.cfb");
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
    let source = result_object(&guest, 18);
    let stream = new_stream(&mut guest, source, "Payload");
    guest.memory.write_bytes(DATA, b"move").unwrap();
    assert_eq!(invoke(&mut guest, stream, 4, &[DATA, 4, COUNT]), S_OK);
    release(&mut guest, stream);
    wide(&mut guest, PATH, "C:\\target.cfb");
    assert_eq!(
        guest.call(
            "StgCreateDocfile",
            &[PATH, STGM_READWRITE_EXCLUSIVE, 0, OUT]
        ),
        S_OK
    );
    let target = result_object(&guest, 18);
    wide(&mut guest, NAME, "Payload");
    wide(&mut guest, OTHER, "Moved");
    assert_eq!(
        invoke(&mut guest, source, 8, &[NAME, target, OTHER, 0]),
        S_OK
    );
    release(&mut guest, source);
    release(&mut guest, target);
    assert_eq!(
        guest.call("StgOpenStorage", &[PATH, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]),
        S_OK
    );
    let target = result_object(&guest, 18);
    let stream = open_stream(&mut guest, target, "Moved", STGM_READ_EXCLUSIVE);
    assert_eq!(invoke(&mut guest, stream, 3, &[DATA, 4, COUNT]), S_OK);
    assert_eq!(bytes(&guest, DATA, 4), b"move");
    release(&mut guest, stream);
    release(&mut guest, target);
    wide(&mut guest, PATH, "C:\\source.cfb");
    assert_eq!(
        guest.call("StgOpenStorage", &[PATH, 0, STGM_READ_EXCLUSIVE, 0, 0, OUT]),
        S_OK
    );
    let source = result_object(&guest, 18);
    wide(&mut guest, NAME, "Payload");
    assert_eq!(
        invoke(
            &mut guest,
            source,
            4,
            &[NAME, 0, STGM_READ_EXCLUSIVE, 0, OUT]
        ),
        STG_E_FILENOTFOUND
    );
    release(&mut guest, source);
}
