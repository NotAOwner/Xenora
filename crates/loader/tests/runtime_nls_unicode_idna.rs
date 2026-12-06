// SPDX-License-Identifier: GPL-3.0-or-later

//! Original registry-level guests exercise the Win64 call boundary with
//! known answers from UAX #15, RFC 3492, public NLS flags and civic DST rules.

mod support;

use std::sync::Arc;
use support::{Guest, SCRATCH, routine};
use xenora_loader::services::{MockClock, ServicesState};

const SRC: u64 = SCRATCH;
const OTHER: u64 = SCRATCH + 0x200;
const DST: u64 = SCRATCH + 0x400;
const LOCALE: u64 = SCRATCH + 0x600;
const AUX: u64 = SCRATCH + 0x800;
const EXTRA: u64 = SCRATCH + 0xa00;
const NEG_ONE: u64 = u32::MAX as u64;

fn wide(g: &mut Guest, address: u64, text: &str) {
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    g.memory.write_bytes(address, &bytes).unwrap();
}

fn bytes(g: &Guest, address: u64, length: usize) -> Vec<u8> {
    let mut out = vec![0; length];
    g.memory.read_bytes(address, &mut out).unwrap();
    out
}

fn text(g: &Guest, address: u64, length: usize) -> String {
    let units: Vec<_> = (0..length as u64)
        .map(|i| g.u16_at(address + 2 * i))
        .collect();
    String::from_utf16(&units).unwrap()
}

const NORMALIZ: &[(&str, &str)] = &[
    ("normaliz.dll", "NormalizeString"),
    ("normaliz.dll", "IsNormalizedString"),
    ("normaliz.dll", "IdnToAscii"),
    ("normaliz.dll", "IdnToUnicode"),
    ("normaliz.dll", "IdnToNameprepUnicode"),
    ("kernel32.dll", "GetLastError"),
];
const KERNEL_MIRRORS: &[(&str, &str)] = &[
    ("kernel32.dll", "NormalizeString"),
    ("kernel32.dll", "IsNormalizedString"),
    ("kernel32.dll", "IdnToAscii"),
    ("kernel32.dll", "IdnToUnicode"),
    ("kernel32.dll", "IdnToNameprepUnicode"),
    ("kernel32.dll", "GetLastError"),
];

const API_SET_MIRRORS: &[(&str, &str)] = &[
    (
        "api-ms-win-core-normalization-l1-1-0.dll",
        "NormalizeString",
    ),
    (
        "api-ms-win-core-normalization-l1-1-0.dll",
        "IsNormalizedString",
    ),
    ("api-ms-win-core-localization-l1-2-0.dll", "IdnToAscii"),
    ("api-ms-win-core-localization-l1-2-0.dll", "IdnToUnicode"),
    (
        "api-ms-win-core-normalization-l1-1-0.dll",
        "IdnToNameprepUnicode",
    ),
    ("kernel32.dll", "GetLastError"),
];

#[test]
fn normalization_and_idna_mirrors() {
    for imports in [NORMALIZ, KERNEL_MIRRORS, API_SET_MIRRORS] {
        let mut g = Guest::new(imports, &[]);
        // UTF-16 length queries distinguish an explicit span from -1.
        wide(&mut g, SRC, "e\u{301}");
        g.memory.write_u16(DST, 0xa55a).unwrap();
        assert_eq!(g.call("NormalizeString", &[1, SRC, 2, DST, 0]), 1);
        assert_eq!(g.u16_at(DST), 0xa55a);
        assert_eq!(g.call("NormalizeString", &[1, SRC, NEG_ONE, 0, 0]), 2);
        assert_eq!(
            g.call("NormalizeString", &[1, SRC, NEG_ONE, DST, 1]) as u32 as i32,
            -2
        );
        assert_eq!(g.error(), 122);
        assert_eq!(g.call("NormalizeString", &[1, SRC, 2, DST, 1]), 1);
        assert_eq!(g.u16_at(DST), 0x00e9);
        assert_eq!(g.call("IsNormalizedString", &[1, SRC, 2]), 0);
        assert_eq!(g.call("IsNormalizedString", &[1, DST, 1]), 1);
        wide(&mut g, SRC, "é");
        assert_eq!(g.call("NormalizeString", &[2, SRC, NEG_ONE, DST, 3]), 3);
        assert_eq!(text(&g, DST, 3), "e\u{301}\0");
        wide(&mut g, SRC, "ﬁé");
        assert_eq!(g.call("NormalizeString", &[5, SRC, NEG_ONE, DST, 4]), 4);
        assert_eq!(text(&g, DST, 4), "fié\0");
        assert_eq!(g.call("NormalizeString", &[6, SRC, NEG_ONE, DST, 5]), 5);
        assert_eq!(text(&g, DST, 5), "fie\u{301}\0");
        // Isolated high surrogate must be rejected for both entry points.
        g.memory.write_u16(SRC, 0xd800).unwrap();
        assert_eq!(g.call("NormalizeString", &[1, SRC, 1, DST, 8]), 0);
        assert_eq!(g.error(), 1113);
        assert_eq!(g.call("IsNormalizedString", &[1, SRC, 1]), 0);
        assert_eq!(g.error(), 1113);
        g.memory.write_u16(SRC, b'A' as u16).unwrap();
        g.memory.write_u16(SRC + 2, 0xdc00).unwrap();
        assert_eq!(
            g.call("NormalizeString", &[1, SRC, 2, DST, 8]) as u32 as i32,
            -1
        );
        assert_eq!(g.error(), 1113);
        assert_eq!(g.call("NormalizeString", &[1, 0, 1, DST, 8]), 0);
        assert_eq!(g.error(), 87);
        assert_eq!(g.call("NormalizeString", &[3, SRC, 1, DST, 8]), 0);
        assert_eq!(g.error(), 87);
        wide(&mut g, SRC, "😀");
        assert_eq!(g.call("NormalizeString", &[1, SRC, 2, DST, 2]), 2);
        assert_eq!(text(&g, DST, 2), "😀");

        // RFC 3492 encoding for bücher, followed by a separate DNS label.
        wide(&mut g, SRC, "bücher.example");
        let required = g.call("IdnToAscii", &[2, SRC, NEG_ONE, 0, 0]);
        assert_eq!(required, 22);
        assert_eq!(
            g.call("IdnToAscii", &[2, SRC, NEG_ONE, DST, required - 1]),
            0
        );
        assert_eq!(g.error(), 122);
        assert_eq!(
            g.call("IdnToAscii", &[2, SRC, NEG_ONE, DST, required]),
            required
        );
        assert_eq!(text(&g, DST, required as usize), "xn--bcher-kva.example\0");
        assert_eq!(g.call("IdnToUnicode", &[2, DST, NEG_ONE, OTHER, 64]), 15);
        assert_eq!(text(&g, OTHER, 15), "bücher.example\0");
        wide(&mut g, SRC, "ＢÜCHER");
        assert_eq!(
            g.call("IdnToNameprepUnicode", &[2, SRC, NEG_ONE, DST, 7]),
            7
        );
        assert_eq!(text(&g, DST, 7), "bücher\0");
        wide(&mut g, SRC, "Straße");
        assert_eq!(
            g.call("IdnToNameprepUnicode", &[2, SRC, NEG_ONE, DST, 8]),
            8
        );
        assert_eq!(text(&g, DST, 8), "strasse\0");
        wide(&mut g, SRC, "XN--BCHER-KVA");
        assert_eq!(
            g.call("IdnToNameprepUnicode", &[2, SRC, NEG_ONE, DST, 14]),
            14
        );
        assert_eq!(text(&g, DST, 14), "xn--bcher-kva\0");
        for name in ["-foo.example", "a_b.example", "xn--.example", "😀.example"] {
            wide(&mut g, SRC, name);
            assert_eq!(g.call("IdnToAscii", &[2, SRC, NEG_ONE, DST, 64]), 0);
            assert_eq!(g.error(), 123);
        }
        wide(&mut g, SRC, "example");
        assert_eq!(g.call("IdnToAscii", &[0x40, SRC, NEG_ONE, DST, 64]), 0);
        assert_eq!(g.error(), 1004);
    }
}

const STRINGS: &[(&str, &str)] = &[
    ("kernel32.dll", "GetLastError"),
    ("kernel32.dll", "CompareStringEx"),
    ("kernel32.dll", "CompareStringOrdinal"),
    ("kernel32.dll", "LCMapStringEx"),
    ("kernel32.dll", "GetStringTypeW"),
    ("kernel32.dll", "FindNLSStringEx"),
    ("kernel32.dll", "FindNLSString"),
    ("kernel32.dll", "FoldStringW"),
    ("kernel32.dll", "FoldStringA"),
];

fn compare(g: &mut Guest, flags: u64) -> u64 {
    g.call(
        "CompareStringEx",
        &[LOCALE, flags, SRC, NEG_ONE, OTHER, NEG_ONE, 0, 0, 0],
    )
}
fn map(g: &mut Guest, flags: u64, input: u64, output: u64, capacity: u64) -> u64 {
    g.call(
        "LCMapStringEx",
        &[LOCALE, flags, input, NEG_ONE, output, capacity, 0, 0, 0],
    )
}

#[test]
fn unicode_comparison_classification_and_transformations() {
    let mut g = Guest::new(STRINGS, &[]);
    wide(&mut g, LOCALE, "fr-FR");
    wide(&mut g, SRC, "café");
    wide(&mut g, OTHER, "cafe");
    assert_eq!(compare(&mut g, 2), 2);
    assert_eq!(compare(&mut g, 0), 3);
    wide(&mut g, LOCALE, "tr-TR");
    wide(&mut g, SRC, "I");
    wide(&mut g, OTHER, "ı");
    assert_eq!(compare(&mut g, 0x10), 2);
    wide(&mut g, SRC, "İ");
    wide(&mut g, OTHER, "i");
    assert_eq!(compare(&mut g, 0x10), 2);
    wide(&mut g, LOCALE, "en-US");
    wide(&mut g, SRC, "item2");
    wide(&mut g, OTHER, "item10");
    assert_eq!(compare(&mut g, 8), 1);
    // Sort keys are byte counts (not WCHAR counts), include a terminal zero,
    // and compare in the same order as the linguistic comparison.
    let a = map(&mut g, 0x408, SRC, 0, 0);
    let b = map(&mut g, 0x408, OTHER, 0, 0);
    assert!(a > 1 && b > 1);
    assert_eq!(map(&mut g, 0x408, SRC, DST, a - 1), 0);
    assert_eq!(g.error(), 122);
    assert_eq!(map(&mut g, 0x408, SRC, DST, a), a);
    assert_eq!(map(&mut g, 0x408, OTHER, AUX, b), b);
    let first = bytes(&g, DST, a as usize);
    let second = bytes(&g, AUX, b as usize);
    assert_eq!(first.last(), Some(&0));
    assert_eq!(second.last(), Some(&0));
    assert!(first < second);
    assert_eq!(
        g.call("CompareStringOrdinal", &[SRC, NEG_ONE, OTHER, NEG_ONE, 0]),
        3
    );
    assert_eq!(compare(&mut g, 0x40000000), 0);
    assert_eq!(g.error(), 1004);

    wide(&mut g, SRC, "Aéא١");
    assert_eq!(g.call("GetStringTypeW", &[1, SRC, 4, DST]), 1);
    assert_eq!(g.u16_at(DST) & 0x181, 0x181);
    assert_eq!(g.u16_at(DST + 2) & 0x102, 0x102);
    assert_eq!(g.u16_at(DST + 6) & 4, 4);
    assert_eq!(g.call("GetStringTypeW", &[2, SRC, 4, DST]), 1);
    assert_eq!(g.u16_at(DST), 1);
    assert_eq!(g.u16_at(DST + 4), 2);
    assert_eq!(g.u16_at(DST + 6), 6);
    wide(&mut g, SRC, "カあ");
    assert_eq!(g.call("GetStringTypeW", &[3, SRC, 2, DST]), 1);
    assert_eq!(g.u16_at(DST) & 0x10, 0x10);
    assert_eq!(g.u16_at(DST + 2) & 0x20, 0x20);
    // C3 explicitly describes the high and low halves of a surrogate pair.
    wide(&mut g, SRC, "😀");
    assert_eq!(g.call("GetStringTypeW", &[3, SRC, 2, DST]), 1);
    assert_eq!(g.u16_at(DST) & 0x1800, 0x0800);
    assert_eq!(g.u16_at(DST + 2) & 0x1800, 0x1000);
    assert_eq!(g.call("GetStringTypeW", &[1, SRC, 2, DST]), 1);
    assert_eq!(g.u16_at(DST), 0x0200);
    assert_eq!(g.u16_at(DST + 2), 0x0200);
    wide(&mut g, LOCALE, "ja-JP");
    wide(&mut g, SRC, "ガ");
    assert_eq!(map(&mut g, 0x400000, SRC, DST, 3), 3);
    assert_eq!(text(&g, DST, 3), "ｶﾞ\0");
    assert_eq!(map(&mut g, 0x100000, SRC, DST, 2), 2);
    assert_eq!(text(&g, DST, 2), "が\0");
    assert_eq!(map(&mut g, 0x300000, SRC, DST, 8), 0);
    assert_eq!(g.error(), 1004);
    wide(&mut g, SRC, "Ａﬁ²");
    assert_eq!(g.call("FoldStringW", &[0x10, SRC, NEG_ONE, DST, 5]), 5);
    assert_eq!(text(&g, DST, 5), "Afi2\0");
    g.memory.write_bytes(SRC, "ﬁ\0".as_bytes()).unwrap();
    assert_eq!(g.call("FoldStringA", &[0x2000, SRC, NEG_ONE, DST, 3]), 3);
    assert_eq!(bytes(&g, DST, 3), b"fi\0");

    wide(&mut g, SRC, "xxCafé");
    wide(&mut g, OTHER, "cafe");
    assert_eq!(
        g.call(
            "FindNLSStringEx",
            &[LOCALE, 0x400003, SRC, NEG_ONE, OTHER, NEG_ONE, AUX, 0, 0, 0]
        ),
        2
    );
    assert_eq!(g.u32_at(AUX), 4);
    // The classic LCID variant reports UTF-16 unit offsets, so the
    // supplementary scalar occupies two units before the first match.
    wide(&mut g, SRC, "😀cafe--café");
    for (flags, expected) in [(0x400003, 2), (0x800003, 8)] {
        assert_eq!(
            g.call(
                "FindNLSString",
                &[0x040c, flags, SRC, NEG_ONE, OTHER, NEG_ONE, AUX]
            ),
            expected
        );
        assert_eq!(g.u32_at(AUX), 4);
    }
    wide(&mut g, OTHER, "missing");
    assert_eq!(
        g.call(
            "FindNLSString",
            &[0x040c, 0x400003, SRC, NEG_ONE, OTHER, NEG_ONE, AUX]
        ) as u32,
        u32::MAX
    );
    assert_eq!(g.error(), 0);
    assert_eq!(
        g.call(
            "FindNLSString",
            &[0x040c, 0xc00003, SRC, NEG_ONE, OTHER, NEG_ONE, AUX]
        ) as u32,
        u32::MAX
    );
    assert_eq!(g.error(), 1004);
    wide(&mut g, LOCALE, "bad-locale");
    assert_eq!(compare(&mut g, 0), 0);
    assert_eq!(g.error(), 87);
}

const LOCALES: &[(&str, &str)] = &[
    ("kernel32.dll", "GetLastError"),
    ("kernel32.dll", "IsValidLocaleName"),
    ("kernel32.dll", "IsValidLocale"),
    ("kernel32.dll", "LocaleNameToLCID"),
    ("kernel32.dll", "LCIDToLocaleName"),
    ("kernel32.dll", "ResolveLocaleName"),
    ("kernel32.dll", "GetLocaleInfoEx"),
    ("kernel32.dll", "GetNumberFormatEx"),
    ("kernel32.dll", "GetNumberFormatW"),
    ("kernel32.dll", "GetCurrencyFormatW"),
    ("kernel32.dll", "GetCalendarInfoEx"),
    ("kernel32.dll", "GetCurrencyFormatEx"),
    ("kernel32.dll", "GetDateFormatEx"),
    ("kernel32.dll", "EnumSystemLocalesEx"),
];

#[test]
fn locale_identity_metadata_number_picture_and_enumeration() {
    // Callback records the first WCHAR and flags through R8 (the supplied
    // LPARAM), then stops enumeration by returning FALSE.
    // movzx eax,word ptr [rcx]; mov [r8],eax; mov [r8+4],edx; xor eax,eax; ret
    let callback = vec![
        0x0f, 0xb7, 0x01, 0x41, 0x89, 0x00, 0x41, 0x89, 0x50, 0x04, 0x31, 0xc0, 0xc3,
    ];
    let mut g = Guest::new(LOCALES, &[callback]);
    wide(&mut g, LOCALE, "fr-FR");
    assert_eq!(g.call("IsValidLocaleName", &[LOCALE]), 1);
    // LCID_INSTALLED and LCID_SUPPORTED, each accepted individually.
    assert_eq!(g.call("IsValidLocale", &[0x040c, 1]), 1);
    assert_eq!(g.call("IsValidLocale", &[0x040c, 2]), 1);
    assert_eq!(g.call("IsValidLocale", &[0xffff, 1]), 0);
    assert_eq!(g.call("IsValidLocale", &[0x040c, 0]), 0);
    assert_eq!(g.call("LocaleNameToLCID", &[LOCALE, 0]), 0x040c);
    assert_eq!(g.call("LCIDToLocaleName", &[0x040c, DST, 6, 0]), 6);
    assert_eq!(text(&g, DST, 6), "fr-FR\0");
    wide(&mut g, LOCALE, "fr");
    assert_eq!(g.call("ResolveLocaleName", &[LOCALE, DST, 6]), 6);
    assert_eq!(text(&g, DST, 6), "fr-FR\0");
    wide(&mut g, LOCALE, "fr-FR");
    // LOCALE_IDEFAULTANSICODEPAGE | LOCALE_RETURN_NUMBER: two WCHAR units.
    assert_eq!(g.call("GetLocaleInfoEx", &[LOCALE, 0x20001004, 0, 0]), 2);
    assert_eq!(g.call("GetLocaleInfoEx", &[LOCALE, 0x20001004, DST, 1]), 0);
    assert_eq!(g.error(), 122);
    assert_eq!(g.call("GetLocaleInfoEx", &[LOCALE, 0x20001004, DST, 2]), 2);
    assert_eq!(g.u32_at(DST), 1252);
    assert_eq!(g.call("GetLocaleInfoEx", &[LOCALE, 0x000e, DST, 2]), 2);
    assert_eq!(text(&g, DST, 2), ",\0");
    wide(&mut g, LOCALE, "ja-JP");
    assert_eq!(g.call("GetLocaleInfoEx", &[LOCALE, 0x0038, DST, 3]), 3);
    assert_eq!(text(&g, DST, 3), "1月\0");
    wide(&mut g, LOCALE, "en-US");
    wide(&mut g, SRC, "1234.567");
    assert_eq!(g.call("GetNumberFormatEx", &[LOCALE, 0, SRC, 0, 0, 0]), 9);
    assert_eq!(g.call("GetNumberFormatEx", &[LOCALE, 0, SRC, 0, DST, 8]), 0);
    assert_eq!(g.error(), 122);
    assert_eq!(g.call("GetNumberFormatEx", &[LOCALE, 0, SRC, 0, DST, 9]), 9);
    assert_eq!(text(&g, DST, 9), "1,234.57\0");
    assert_eq!(
        g.call("GetCurrencyFormatEx", &[LOCALE, 0, SRC, 0, DST, 10]),
        10
    );
    assert_eq!(text(&g, DST, 10), "$1,234.57\0");
    assert_eq!(g.call("GetNumberFormatW", &[0x0409, 0, SRC, 0, DST, 9]), 9);
    assert_eq!(text(&g, DST, 9), "1,234.57\0");
    assert_eq!(
        g.call("GetCurrencyFormatW", &[0x0409, 0, SRC, 0, DST, 10]),
        10
    );
    assert_eq!(text(&g, DST, 10), "$1,234.57\0");
    assert_eq!(g.call("GetNumberFormatW", &[0x0409, 0, SRC, 0, DST, 8]), 0);
    assert_eq!(g.error(), 122);
    assert_eq!(
        g.call("GetCurrencyFormatW", &[0xffff, 0, SRC, 0, DST, 10]),
        0
    );
    assert_eq!(g.error(), 87);

    // Win64 NUMBERFMTW layout: three DWORDs, padding, two pointers,
    // negative-order DWORD. 2 decimal places, 3;2 grouping, order 0.
    wide(&mut g, OTHER, ",");
    wide(&mut g, EXTRA, "_");
    g.memory.write_u32(AUX, 2).unwrap();
    g.memory.write_u32(AUX + 4, 1).unwrap();
    g.memory.write_u32(AUX + 8, 32).unwrap();
    g.memory.write_u64(AUX + 16, OTHER).unwrap();
    g.memory.write_u64(AUX + 24, EXTRA).unwrap();
    g.memory.write_u32(AUX + 32, 0).unwrap();
    wide(&mut g, SRC, "-1234567.125");
    let length = g.call("GetNumberFormatEx", &[LOCALE, 0, SRC, AUX, DST, 64]);
    assert_eq!(text(&g, DST, length as usize), "(12_34_567,13)\0");
    // CURRENCYFMTW append positive order and the aligned currency pointer.
    wide(&mut g, EXTRA + 32, "€");
    g.memory.write_u32(AUX + 32, 15).unwrap();
    g.memory.write_u32(AUX + 36, 3).unwrap();
    g.memory.write_u64(AUX + 40, EXTRA + 32).unwrap();
    let length = g.call("GetCurrencyFormatEx", &[LOCALE, 0, SRC, AUX, DST, 64]);
    assert_eq!(text(&g, DST, length as usize), "(12_34_567,13 €)\0");
    wide(&mut g, SRC, "1e10");
    assert_eq!(
        g.call("GetNumberFormatEx", &[LOCALE, 0, SRC, 0, DST, 64]),
        0
    );
    assert_eq!(g.error(), 87);
    wide(&mut g, LOCALE, "fr-FR");
    system_time(&mut g, SRC, [2024, 2, 4, 29, 10, 0, 0, 0]);
    assert_eq!(
        g.call("GetDateFormatEx", &[LOCALE, 0, SRC, 0, DST, 16, 0]),
        11
    );
    assert_eq!(text(&g, DST, 11), "29/02/2024\0");
    // CAL_SSHORTDATE for Gregorian calendar, independent of the host locale.
    assert_eq!(
        g.call("GetCalendarInfoEx", &[LOCALE, 1, 0, 5, DST, 16, 0]),
        11
    );
    assert_eq!(text(&g, DST, 11), "dd/MM/yyyy\0");
    // CAL_ICALINTVALUE | CAL_RETURN_NUMBER writes a DWORD and returns two units.
    assert_eq!(
        g.call("GetCalendarInfoEx", &[LOCALE, 1, 0, 0x20000001, 0, 0, AUX]),
        2
    );
    assert_eq!(g.u32_at(AUX), 1);
    assert_eq!(
        g.call("GetCalendarInfoEx", &[LOCALE, 1, 0, 0x20000001, 0, 0, 0]),
        0
    );
    assert_eq!(g.error(), 87);

    g.memory.write_u32(AUX, 0).unwrap();
    g.memory.write_u32(AUX + 4, 0).unwrap();
    assert_eq!(
        g.call("EnumSystemLocalesEx", &[routine(0), 0x20, AUX, 0]),
        1
    );
    assert_eq!(g.u32_at(AUX + 4) & 0x20, 0x20);
}

const ZONES: &[(&str, &str)] = &[
    ("kernel32.dll", "GetLocalTime"),
    ("kernel32.dll", "GetSystemTime"),
    ("kernel32.dll", "GetLastError"),
    ("kernel32.dll", "GetDynamicTimeZoneInformation"),
    (
        "api-ms-win-core-timezone-l1-1-0.dll",
        "GetTimeZoneInformation",
    ),
    (
        "api-ms-win-core-timezone-l1-1-0.dll",
        "SetTimeZoneInformation",
    ),
    ("kernel32.dll", "SetDynamicTimeZoneInformation"),
    ("kernel32.dll", "EnumDynamicTimeZoneInformation"),
    ("kernel32.dll", "GetTimeZoneInformationForYear"),
    ("kernel32.dll", "SystemTimeToTzSpecificLocalTimeEx"),
    ("kernel32.dll", "TzSpecificLocalTimeToSystemTimeEx"),
    ("kernel32.dll", "SystemTimeToTzSpecificLocalTime"),
    (
        "api-ms-win-core-timezone-l1-1-0.dll",
        "TzSpecificLocalTimeToSystemTime",
    ),
];

fn system_time(g: &mut Guest, address: u64, fields: [u16; 8]) {
    for (i, field) in fields.into_iter().enumerate() {
        g.memory.write_u16(address + 2 * i as u64, field).unwrap();
    }
}
fn read_time(g: &Guest, address: u64) -> [u16; 8] {
    std::array::from_fn(|i| g.u16_at(address + 2 * i as u64))
}

fn find_zone(g: &mut Guest, name: &str) {
    for index in 0..32 {
        let result = g.call("EnumDynamicTimeZoneInformation", &[index, AUX]);
        assert_eq!(result, 0, "missing zone {name}");
        let units: Vec<_> = (0..128)
            .map(|i| g.u16_at(AUX + 172 + i * 2))
            .take_while(|&u| u != 0)
            .collect();
        if String::from_utf16(&units).unwrap() == name {
            return;
        }
    }
    panic!("missing zone {name}");
}

#[test]
fn timezone_structures_and_dst_boundaries() {
    // 2024-02-29T13:04:05Z filetime derived from Gregorian calendar.
    let state = ServicesState::new(Arc::new(MockClock::new(133_536_854_450_000_000)));
    let mut g = Guest::with_state(ZONES, &[], state);
    assert_eq!(g.call("GetDynamicTimeZoneInformation", &[DST]), 0);
    assert_eq!(text(&g, DST + 172, 4), "UTC\0");
    assert_eq!(g.call("GetTimeZoneInformation", &[EXTRA]), 0);
    assert_eq!(g.u32_at(EXTRA), 0);
    assert_eq!(g.call("GetTimeZoneInformation", &[0]) as u32, u32::MAX);
    assert_eq!(g.error(), 87);
    find_zone(&mut g, "Pacific Standard Time");
    assert_eq!(
        g.call("GetTimeZoneInformationForYear", &[2024, AUX, EXTRA]),
        1
    );
    assert_eq!(g.u32_at(EXTRA), 480);
    assert_eq!(g.u32_at(EXTRA + 168) as i32, -60);
    // 2024 March 10, second Sunday, 02:00 PST jumps to 03:00 PDT.
    assert_eq!(read_time(&g, EXTRA + 152), [0, 3, 0, 2, 2, 0, 0, 0]);
    system_time(&mut g, SRC, [2024, 3, 0, 10, 9, 59, 59, 0]);
    assert_eq!(
        g.call("SystemTimeToTzSpecificLocalTimeEx", &[AUX, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 3, 0, 10, 1, 59, 59, 0]);
    system_time(&mut g, SRC, [2024, 3, 0, 10, 10, 0, 0, 0]);
    assert_eq!(
        g.call("SystemTimeToTzSpecificLocalTime", &[EXTRA, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 3, 0, 10, 3, 0, 0, 0]);
    system_time(&mut g, SRC, [2024, 3, 0, 10, 2, 30, 0, 0]);
    // Microsoft's Ex conversion selects standard bias for the skipped time.
    assert_eq!(
        g.call("TzSpecificLocalTimeToSystemTimeEx", &[AUX, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 3, 0, 10, 10, 30, 0, 0]);
    // The classic API instead chooses daylight bias for a skipped time.
    assert_eq!(
        g.call("TzSpecificLocalTimeToSystemTime", &[EXTRA, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 3, 0, 10, 9, 30, 0, 0]);
    // The repeated autumn time selects daylight bias.
    system_time(&mut g, SRC, [2024, 11, 0, 3, 1, 30, 0, 0]);
    assert_eq!(
        g.call("TzSpecificLocalTimeToSystemTimeEx", &[AUX, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 11, 0, 3, 8, 30, 0, 0]);
    assert_eq!(g.call("SetDynamicTimeZoneInformation", &[AUX]), 1);
    assert_eq!(g.call("GetDynamicTimeZoneInformation", &[DST]), 1);
    assert_eq!(text(&g, DST + 172, 22), "Pacific Standard Time\0");
    g.call("GetLocalTime", &[DST]);
    assert_eq!(read_time(&g, DST), [2024, 2, 4, 29, 5, 4, 5, 0]);
    g.call("GetSystemTime", &[DST]);
    assert_eq!(read_time(&g, DST), [2024, 2, 4, 29, 13, 4, 5, 0]);

    find_zone(&mut g, "AUS Eastern Standard Time");
    // Sydney is on daylight time in January 2024 and standard time in July.
    system_time(&mut g, SRC, [2024, 1, 1, 1, 0, 0, 0, 0]);
    assert_eq!(
        g.call("SystemTimeToTzSpecificLocalTimeEx", &[AUX, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 1, 1, 1, 11, 0, 0, 0]);
    system_time(&mut g, SRC, [2024, 7, 1, 1, 0, 0, 0, 0]);
    assert_eq!(
        g.call("SystemTimeToTzSpecificLocalTimeEx", &[AUX, SRC, DST]),
        1
    );
    assert_eq!(read_time(&g, DST), [2024, 7, 1, 1, 10, 0, 0, 0]);
    assert_eq!(
        g.call("GetTimeZoneInformationForYear", &[1500, AUX, DST]),
        0
    );
    assert_eq!(g.error(), 87);
    assert_eq!(g.call("EnumDynamicTimeZoneInformation", &[999, DST]), 259);

    // Set a classic TIME_ZONE_INFORMATION with no DST and fixed UTC+02:00.
    // Bias is the number of minutes added to local time to obtain UTC.
    g.memory.write_bytes(EXTRA, &[0; 172]).unwrap();
    g.memory.write_u32(EXTRA, (-120_i32) as u32).unwrap();
    wide(&mut g, EXTRA + 4, "UTC+02:00");
    assert_eq!(g.call("SetTimeZoneInformation", &[EXTRA]), 1);
    assert_eq!(g.call("GetTimeZoneInformation", &[DST]), 0);
    assert_eq!(g.u32_at(DST) as i32, -120);
    assert_eq!(text(&g, DST + 4, 10), "UTC+02:00\0");
    // Null timezone pointer selects the current session rule.
    system_time(&mut g, SRC, [2024, 2, 4, 29, 23, 30, 0, 0]);
    assert_eq!(g.call("SystemTimeToTzSpecificLocalTime", &[0, SRC, DST]), 1);
    assert_eq!(read_time(&g, DST), [2024, 3, 5, 1, 1, 30, 0, 0]);
    // A malformed transition pair is rejected with the existing session
    // selection still intact.
    system_time(&mut g, EXTRA + 152, [0, 3, 0, 2, 2, 0, 0, 0]);
    assert_eq!(g.call("SetTimeZoneInformation", &[EXTRA]), 0);
    assert_eq!(g.error(), 1901);
    assert_eq!(g.call("GetDynamicTimeZoneInformation", &[DST]), 0);
    assert_eq!(g.u32_at(DST) as i32, -120);
    assert_eq!(g.u16_at(DST + 172), 0);
    assert_eq!(bytes(&g, DST + 428, 1), [1]);
}
