// SPDX-License-Identifier: GPL-3.0-or-later

//! PE-bound checks for Win32 registry key enumeration. Expectations follow the
//! public RegEnumKeyExW contract: direct subkeys only, size in characters
//! including the terminator on input and excluding it on output, and the
//! documented ERROR_MORE_DATA / ERROR_NO_MORE_ITEMS results.

mod support;

use support::{Guest, SCRATCH};

const ADVAPI32: &str = "advapi32.dll";
const KERNEL32: &str = "kernel32.dll";

const HKCU: u64 = 0x8000_0001;
const KEY_QUERY_VALUE: u64 = 1;
const KEY_ENUMERATE_SUB_KEYS: u64 = 8;
const ERROR_ACCESS_DENIED: u64 = 5;
const ERROR_INVALID_PARAMETER: u64 = 87;
const ERROR_MORE_DATA: u64 = 234;
const ERROR_NO_MORE_ITEMS: u64 = 259;

const NAME: u64 = SCRATCH + 0x100;
const OUTPUT: u64 = SCRATCH + 0x8;
const DISPOSITION: u64 = SCRATCH + 0x10;
const SIZE: u64 = SCRATCH + 0x300;
const CLASS: u64 = SCRATCH + 0x320;
const CLASS_SIZE: u64 = SCRATCH + 0x340;
const LAST_WRITE: u64 = SCRATCH + 0x360;
const NAME_CAPACITY: u64 = 64;

const IMPORTS_W: &[(&str, &str)] = &[
    (ADVAPI32, "RegCreateKeyExW"),
    (ADVAPI32, "RegOpenKeyExW"),
    (ADVAPI32, "RegEnumKeyExW"),
    (ADVAPI32, "RegCloseKey"),
    (KERNEL32, "GetLastError"),
];

const IMPORTS_A: &[(&str, &str)] = &[
    (ADVAPI32, "RegCreateKeyExW"),
    (ADVAPI32, "RegOpenKeyExW"),
    (ADVAPI32, "RegEnumKeyExA"),
    (ADVAPI32, "RegCloseKey"),
    (KERNEL32, "GetLastError"),
];

fn wide(guest: &mut Guest, text: &str) {
    for (index, unit) in text.encode_utf16().chain([0]).enumerate() {
        guest
            .memory
            .write_u16(NAME + index as u64 * 2, unit)
            .unwrap();
    }
}

fn create(guest: &mut Guest, path: &str) -> u64 {
    wide(guest, path);
    assert_eq!(
        guest.call(
            "RegCreateKeyExW",
            &[
                HKCU,
                NAME,
                0,
                0,
                0,
                KEY_ENUMERATE_SUB_KEYS,
                0,
                OUTPUT,
                DISPOSITION
            ]
        ),
        0,
        "create {path}"
    );
    guest.u64_at(OUTPUT)
}

fn open(guest: &mut Guest, path: &str, access: u64) -> u64 {
    wide(guest, path);
    assert_eq!(
        guest.call("RegOpenKeyExW", &[HKCU, NAME, 0, access, OUTPUT]),
        0,
        "open {path}"
    );
    guest.u64_at(OUTPUT)
}

fn enum_w(guest: &mut Guest, key: u64, index: u32, capacity: u64) -> u64 {
    guest.memory.write_u32(SIZE, capacity as u32).unwrap();
    guest.call(
        "RegEnumKeyExW",
        &[key, u64::from(index), NAME, SIZE, 0, 0, 0, 0],
    )
}

fn enum_a(guest: &mut Guest, key: u64, index: u32, capacity: u64) -> u64 {
    guest.memory.write_u32(SIZE, capacity as u32).unwrap();
    guest.call(
        "RegEnumKeyExA",
        &[key, u64::from(index), NAME, SIZE, 0, 0, 0, 0],
    )
}

fn name_at(guest: &Guest, units: usize) -> String {
    let mut bytes = vec![0u8; units * 2];
    guest.memory.read_bytes(NAME, &mut bytes).unwrap();
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn reg_enum_key_ex_enumerates_direct_subkeys_and_sizes() {
    {
        let mut guest = Guest::new(IMPORTS_W, &[]);
        let software = create(&mut guest, "Software");
        for path in [
            "Software\\Alpha",
            "Software\\Beta",
            "Software\\Beta\\Nested",
            "Software\\Gamma",
        ] {
            let handle = create(&mut guest, path);
            assert_eq!(guest.call("RegCloseKey", &[handle]), 0);
        }

        // Direct subkeys only, in the model's deterministic name order.
        for (index, expected) in [(0, "ALPHA"), (1, "BETA"), (2, "GAMMA")] {
            assert_eq!(enum_w(&mut guest, software, index, NAME_CAPACITY), 0);
            assert_eq!(guest.u32_at(SIZE), expected.len() as u32);
            assert_eq!(name_at(&guest, expected.len()), expected);
        }
        assert_eq!(
            enum_w(&mut guest, software, 3, NAME_CAPACITY),
            ERROR_NO_MORE_ITEMS
        );
        assert_eq!(guest.error(), ERROR_NO_MORE_ITEMS);

        // The nested key belongs to Beta, not to Software.
        let beta = open(&mut guest, "Software\\Beta", KEY_ENUMERATE_SUB_KEYS);
        assert_eq!(enum_w(&mut guest, beta, 0, NAME_CAPACITY), 0);
        assert_eq!(name_at(&guest, 6), "NESTED");
        assert_eq!(
            enum_w(&mut guest, beta, 1, NAME_CAPACITY),
            ERROR_NO_MORE_ITEMS
        );
        assert_eq!(guest.call("RegCloseKey", &[beta]), 0);

        // A predefined root enumerates its own direct subkeys.
        assert_eq!(enum_w(&mut guest, HKCU, 0, NAME_CAPACITY), 0);
        assert_eq!(name_at(&guest, 8), "SOFTWARE");
        assert_eq!(
            enum_w(&mut guest, HKCU, 1, NAME_CAPACITY),
            ERROR_NO_MORE_ITEMS
        );

        // A short name buffer reports the required size including the
        // terminator and copies no name.
        guest.memory.write_bytes(NAME, b"\xEE\xEE\xEE\xEE").unwrap();
        assert_eq!(enum_w(&mut guest, software, 0, 5), ERROR_MORE_DATA);
        assert_eq!(guest.u32_at(SIZE), 6);
        assert_eq!(guest.error(), ERROR_MORE_DATA);
        assert_eq!(guest.memory.read_u16(NAME).unwrap(), 0xEEEE);
        assert_eq!(enum_w(&mut guest, software, 0, 6), 0);
        assert_eq!(guest.u32_at(SIZE), 5);
        assert_eq!(guest.call("RegCloseKey", &[software]), 0);
    }
}

#[test]
fn reg_enum_key_ex_validates_access_reserved_class_and_end() {
    let mut guest = Guest::new(IMPORTS_W, &[]);
    let software = create(&mut guest, "Software");
    let alpha = create(&mut guest, "Software\\Alpha");
    assert_eq!(guest.call("RegCloseKey", &[alpha]), 0);

    // Enumeration requires KEY_ENUMERATE_SUB_KEYS.
    let query_only = open(&mut guest, "Software", KEY_QUERY_VALUE);
    assert_eq!(
        enum_w(&mut guest, query_only, 0, NAME_CAPACITY),
        ERROR_ACCESS_DENIED
    );
    assert_eq!(guest.error(), ERROR_ACCESS_DENIED);
    assert_eq!(guest.call("RegCloseKey", &[query_only]), 0);

    // lpReserved must be null, and the name and size pointers are required.
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    assert_eq!(
        guest.call("RegEnumKeyExW", &[software, 0, NAME, SIZE, 1, 0, 0, 0]),
        ERROR_INVALID_PARAMETER
    );
    assert_eq!(
        guest.call("RegEnumKeyExW", &[software, 0, 0, SIZE, 0, 0, 0, 0]),
        ERROR_INVALID_PARAMETER
    );
    assert_eq!(
        guest.call("RegEnumKeyExW", &[software, 0, NAME, 0, 0, 0, 0, 0]),
        ERROR_INVALID_PARAMETER
    );

    // An empty class is returned through the optional wide class buffer.
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    guest.memory.write_u32(CLASS_SIZE, 1).unwrap();
    guest.memory.write_u16(CLASS, 0xEEEE).unwrap();
    guest.memory.write_bytes(LAST_WRITE, &[0xFF; 8]).unwrap();
    assert_eq!(
        guest.call(
            "RegEnumKeyExW",
            &[software, 0, NAME, SIZE, 0, CLASS, CLASS_SIZE, LAST_WRITE]
        ),
        0
    );
    assert_eq!(guest.u32_at(CLASS_SIZE), 0);
    assert_eq!(guest.memory.read_u16(CLASS).unwrap(), 0);
    assert_eq!(guest.memory.read_u64(LAST_WRITE).unwrap(), 0);

    // A null class buffer with a size, or a short class buffer, fails as
    // documented.
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    assert_eq!(
        guest.call(
            "RegEnumKeyExW",
            &[software, 0, NAME, SIZE, 0, 0, CLASS_SIZE, 0]
        ),
        0
    );
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    guest.memory.write_u32(CLASS_SIZE, 0).unwrap();
    assert_eq!(
        guest.call(
            "RegEnumKeyExW",
            &[software, 0, NAME, SIZE, 0, CLASS, CLASS_SIZE, 0]
        ),
        ERROR_MORE_DATA
    );
    assert_eq!(guest.u32_at(CLASS_SIZE), 1);
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    assert_eq!(
        guest.call("RegEnumKeyExW", &[software, 0, NAME, SIZE, 0, CLASS, 0, 0]),
        ERROR_INVALID_PARAMETER
    );

    // Past the last direct subkey the call reports ERROR_NO_MORE_ITEMS.
    assert_eq!(
        enum_w(&mut guest, software, 1, NAME_CAPACITY),
        ERROR_NO_MORE_ITEMS
    );
    assert_eq!(guest.call("RegCloseKey", &[software]), 0);
    assert_eq!(guest.call("RegCloseKey", &[software]), 6);
}

#[test]
fn reg_enum_key_ex_ansi_and_last_write_contract() {
    let mut guest = Guest::new(IMPORTS_A, &[]);
    let software = create(&mut guest, "Software");
    for path in ["Software\\Zulu", "Software\\Alfa"] {
        let handle = create(&mut guest, path);
        assert_eq!(guest.call("RegCloseKey", &[handle]), 0);
    }

    assert_eq!(enum_a(&mut guest, software, 0, NAME_CAPACITY), 0);
    assert_eq!(guest.u32_at(SIZE), 4);
    let mut name = vec![0u8; 5];
    guest.memory.read_bytes(NAME, &mut name).unwrap();
    assert_eq!(name, b"ALFA\0");
    assert_eq!(enum_a(&mut guest, software, 1, NAME_CAPACITY), 0);
    assert_eq!(guest.u32_at(SIZE), 4);

    // A short narrow buffer reports the same character-count contract.
    assert_eq!(enum_a(&mut guest, software, 0, 4), ERROR_MORE_DATA);
    assert_eq!(guest.u32_at(SIZE), 5);
    assert_eq!(enum_a(&mut guest, software, 0, 5), 0);
    assert_eq!(guest.u32_at(SIZE), 4);

    // The synthetic hive stores no class or timestamp; a requested timestamp
    // reads as the epoch.
    guest.memory.write_u32(SIZE, NAME_CAPACITY as u32).unwrap();
    guest.memory.write_bytes(LAST_WRITE, &[0xFF; 8]).unwrap();
    assert_eq!(
        guest.call(
            "RegEnumKeyExA",
            &[software, 0, NAME, SIZE, 0, 0, 0, LAST_WRITE]
        ),
        0
    );
    assert_eq!(guest.memory.read_u64(LAST_WRITE).unwrap(), 0);
    assert_eq!(guest.call("RegCloseKey", &[software]), 0);

    // A stored non-ASCII subkey cannot be narrowed by this host model.
    let mut guest = Guest::new(IMPORTS_A, &[]);
    let software = create(&mut guest, "Software");
    let unicode = create(&mut guest, "Software\\Équipe");
    assert_eq!(guest.call("RegCloseKey", &[unicode]), 0);
    assert_eq!(
        enum_a(&mut guest, software, 0, NAME_CAPACITY),
        ERROR_INVALID_PARAMETER
    );
    assert_eq!(guest.call("RegCloseKey", &[software]), 0);
}
