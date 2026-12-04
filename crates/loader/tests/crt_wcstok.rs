// SPDX-License-Identifier: GPL-3.0-or-later

//! Wide tokenization through the guest import table.
//!
//! The expected sequences come from the Microsoft reference page for
//! `wcstok_s` (its error table, destructive delimiter replacement and
//! documented continuation through `context`), not from the implementation
//! under test.

mod support;

use support::*;
use xenora_loader::cpu::ExitReason;

const UCRT: &str = "ucrtbase.dll";
const STRING_API: &str = "api-ms-win-crt-string-l1-1-0.dll";
const RUNTIME_API: &str = "api-ms-win-crt-runtime-l1-1-0.dll";
const EINVAL: u32 = 22;

const IMPORTS: &[(&str, &str)] = &[
    (UCRT, "wcstok"),
    (UCRT, "wcstok_s"),
    (STRING_API, "wcstok_s"),
    (UCRT, "_errno"),
    (RUNTIME_API, "_set_invalid_parameter_handler"),
];

const TEXT: u64 = SCRATCH;
const TEXT_B: u64 = SCRATCH + 0x100;
const DELIMS: u64 = SCRATCH + 0x400;
const CONTEXT: u64 = SCRATCH + 0x600;
const CONTEXT_B: u64 = SCRATCH + 0x608;
const END: u64 = SCRATCH + SCRATCH_LEN;

/// Write `text` as UTF-16 units and a terminating zero unit.
fn wide(guest: &mut Guest, at: u64, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    for (index, unit) in units.iter().enumerate() {
        guest
            .memory
            .write_u16(at + 2 * index as u64, *unit)
            .unwrap();
    }
    guest
        .memory
        .write_u16(at + 2 * units.len() as u64, 0)
        .unwrap();
}

/// Write raw units and a terminating zero unit.
fn units(guest: &mut Guest, at: u64, values: &[u16]) {
    for (index, unit) in values.iter().enumerate() {
        guest
            .memory
            .write_u16(at + 2 * index as u64, *unit)
            .unwrap();
    }
    guest
        .memory
        .write_u16(at + 2 * values.len() as u64, 0)
        .unwrap();
}

fn text_at(guest: &Guest, at: u64) -> String {
    let mut values = Vec::new();
    let mut address = at;
    loop {
        let unit = guest.memory.read_u16(address).unwrap();
        if unit == 0 {
            return String::from_utf16(&values).unwrap();
        }
        values.push(unit);
        address += 2;
    }
}

fn errno(guest: &mut Guest) -> u32 {
    let address = guest.call("_errno", &[]);
    guest.u32_at(address)
}

#[test]
fn tokens_follow_the_caller_context_and_the_delimiter_set_may_change() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "  alpha,beta;;gamma  ");
    wide(&mut guest, DELIMS, " ,;");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    // Two leading delimiters are skipped; the comma that ends the token is
    // replaced by a terminator and the context resumes past it.
    let first = guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]);
    assert_eq!(first, TEXT + 4);
    assert_eq!(text_at(&guest, first), "alpha");
    assert_eq!(guest.u16_at(TEXT + 2 * 7), 0);
    assert_eq!(guest.u64_at(CONTEXT), TEXT + 2 * 8);

    let second = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    assert_eq!(second, TEXT + 2 * 8);
    assert_eq!(text_at(&guest, second), "beta");

    // The set may differ on every call: the two semicolons are skipped by the
    // narrower set, and the space that ends `gamma` is named again.
    wide(&mut guest, DELIMS, "; ");
    let third = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    assert_eq!(third, TEXT + 2 * 14);
    assert_eq!(text_at(&guest, third), "gamma");
    assert_eq!(guest.u16_at(TEXT + 2 * 19), 0);
    assert_eq!(guest.u64_at(CONTEXT), TEXT + 2 * 20);

    // The trailing space is the last delimiter; the input is then exhausted.
    assert_eq!(guest.call("wcstok_s", &[0, DELIMS, CONTEXT]), 0);
    assert_eq!(guest.u64_at(CONTEXT), 0);
}

#[test]
fn only_the_delimiter_ending_the_token_is_rewritten() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "a,b,c");
    wide(&mut guest, DELIMS, ",");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    assert_eq!(guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]), TEXT);
    // The first comma became a terminator; the second is still a comma and
    // the following character is untouched.
    assert_eq!(guest.u16_at(TEXT + 2), 0);
    assert_eq!(guest.u16_at(TEXT + 4), u16::from(b'b'));
    assert_eq!(guest.u16_at(TEXT + 6), u16::from(b','));

    assert_eq!(
        guest.call("wcstok_s", &[0, DELIMS, CONTEXT]),
        TEXT + 4,
        "the second token starts after the rewritten delimiter"
    );
    assert_eq!(guest.u16_at(TEXT + 6), 0);
}

#[test]
fn two_strings_tokenize_at_once_through_independent_contexts() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "one two");
    wide(&mut guest, TEXT_B, "three four");
    wide(&mut guest, DELIMS, " ");
    guest.memory.write_u64(CONTEXT, 0).unwrap();
    guest.memory.write_u64(CONTEXT_B, 0).unwrap();

    let a1 = guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]);
    let b1 = guest.call("wcstok_s", &[TEXT_B, DELIMS, CONTEXT_B]);
    assert_eq!(text_at(&guest, a1), "one");
    assert_eq!(text_at(&guest, b1), "three");

    let a2 = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    let b2 = guest.call("wcstok_s", &[0, DELIMS, CONTEXT_B]);
    assert_eq!(text_at(&guest, a2), "two");
    assert_eq!(text_at(&guest, b2), "four");
    // Both tokens ran to their terminators, so both contexts are exhausted.
    assert_eq!(guest.u64_at(CONTEXT), 0);
    assert_eq!(guest.u64_at(CONTEXT_B), 0);
}

#[test]
fn non_ascii_delimiters_operate_on_utf16_units() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "h\u{e9}llo\u{2605}w\u{f6}rld");
    wide(&mut guest, DELIMS, "\u{2605}\u{e9}");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    let first = guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]);
    assert_eq!(text_at(&guest, first), "h");
    let second = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    assert_eq!(text_at(&guest, second), "llo");
    let third = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    assert_eq!(text_at(&guest, third), "w\u{f6}rld");
    assert_eq!(guest.u64_at(CONTEXT), 0);
}

#[test]
fn a_token_ending_at_the_last_mapped_unit_is_returned() {
    let mut guest = Guest::new(IMPORTS, &[]);
    // A token followed directly by its terminator in the final unit.
    units(
        &mut guest,
        END - 8,
        &[b'e' as u16, b'n' as u16, b'd' as u16],
    );
    wide(&mut guest, DELIMS, " ");
    guest.memory.write_u64(CONTEXT, 0).unwrap();
    let token = guest.call("wcstok_s", &[END - 8, DELIMS, CONTEXT]);
    assert_eq!(token, END - 8);
    assert_eq!(text_at(&guest, token), "end");
    assert_eq!(guest.u64_at(CONTEXT), 0);

    // A delimiter in the final unit ends the token without reading past the
    // mapped page. There is deliberately no terminator inside the page.
    let mut guest = Guest::new(IMPORTS, &[]);
    guest.memory.write_u16(END - 6, b'a' as u16).unwrap();
    guest.memory.write_u16(END - 4, b'b' as u16).unwrap();
    guest.memory.write_u16(END - 2, b',' as u16).unwrap();
    wide(&mut guest, DELIMS, ",");
    guest.memory.write_u64(CONTEXT, 0).unwrap();
    let token = guest.call("wcstok_s", &[END - 6, DELIMS, CONTEXT]);
    assert_eq!(token, END - 6);
    assert_eq!(text_at(&guest, token), "ab");
    assert_eq!(
        guest.u16_at(END - 2),
        0,
        "the delimiter became a terminator"
    );
    assert_eq!(guest.u64_at(CONTEXT), END);
}

#[test]
fn the_secure_form_dispatches_the_invalid_parameter_handler_then_einval() {
    // A handler that returns without stopping the guest.
    let mut guest = Guest::new(IMPORTS, &[vec![0xc3]]);
    assert_eq!(
        guest.call("_set_invalid_parameter_handler", &[routine(0)]),
        0
    );
    wide(&mut guest, TEXT, "alpha");
    wide(&mut guest, DELIMS, ",");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    // A null context.
    assert_eq!(guest.call("wcstok_s", &[TEXT, DELIMS, 0]), 0);
    assert_eq!(errno(&mut guest), EINVAL);

    // A null delimiter set.
    assert_eq!(guest.call("wcstok_s", &[TEXT, 0, CONTEXT]), 0);
    assert_eq!(errno(&mut guest), EINVAL);

    // A null string whose context already holds a null pointer.
    assert_eq!(guest.call("wcstok_s", &[0, DELIMS, CONTEXT]), 0);
    assert_eq!(errno(&mut guest), EINVAL);

    // The documented table applies to an exhausted stream too: one token is
    // returned, `context` is cleared, and the next call is a validation
    // failure rather than another null answer.
    wide(&mut guest, DELIMS, ",");
    assert_eq!(guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]), TEXT);
    assert_eq!(guest.u64_at(CONTEXT), 0);
    assert_eq!(guest.call("wcstok_s", &[0, DELIMS, CONTEXT]), 0);
    assert_eq!(errno(&mut guest), EINVAL);

    // No validation failure touched the input.
    assert_eq!(text_at(&guest, TEXT), "alpha");
}

#[test]
fn inaccessible_storage_faults_before_the_string_is_rewritten() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "alpha,beta");
    wide(&mut guest, DELIMS, ",");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    // An unmapped context: the delimiter that would end the token must not be
    // rewritten.
    let exit = guest.fails("wcstok_s", &[TEXT, DELIMS, 0xDEAD_0000]);
    assert!(matches!(exit, ExitReason::MemoryFault(_)), "got {exit:?}");
    assert_eq!(guest.u16_at(TEXT + 2 * 5), u16::from(b','));

    // An unmapped delimiter set faults before the string is scanned.
    let exit = guest.fails("wcstok_s", &[TEXT, 0xDEAD_0000, CONTEXT]);
    assert!(matches!(exit, ExitReason::MemoryFault(_)), "got {exit:?}");
    assert_eq!(guest.u16_at(TEXT + 2 * 5), u16::from(b','));
}

#[test]
fn null_context_wcstok_keeps_the_crt_instance_position() {
    let mut guest = Guest::new(IMPORTS, &[]);
    wide(&mut guest, TEXT, "x y z");
    wide(&mut guest, DELIMS, " ");

    // The UCRT header's `_wcstok` inline calls `wcstok(str, delim, 0)`.
    let first = guest.call("wcstok", &[TEXT, DELIMS, 0]);
    assert_eq!(text_at(&guest, first), "x");
    let second = guest.call("wcstok", &[0, DELIMS, 0]);
    assert_eq!(text_at(&guest, second), "y");
    let third = guest.call("wcstok", &[0, DELIMS, 0]);
    assert_eq!(text_at(&guest, third), "z");
    assert_eq!(guest.call("wcstok", &[0, DELIMS, 0]), 0);

    // A fresh string restarts the stream.
    wide(&mut guest, TEXT, "q");
    let restarted = guest.call("wcstok", &[TEXT, DELIMS, 0]);
    assert_eq!(text_at(&guest, restarted), "q");
}

#[test]
fn the_string_api_set_spelling_binds_the_same_secure_export() {
    let mut guest = Guest::new(&[(STRING_API, "wcstok_s")], &[]);
    wide(&mut guest, TEXT, "one/two");
    wide(&mut guest, DELIMS, "/");
    guest.memory.write_u64(CONTEXT, 0).unwrap();

    let first = guest.call("wcstok_s", &[TEXT, DELIMS, CONTEXT]);
    assert_eq!(text_at(&guest, first), "one");
    let second = guest.call("wcstok_s", &[0, DELIMS, CONTEXT]);
    assert_eq!(text_at(&guest, second), "two");
    assert_eq!(guest.u64_at(CONTEXT), 0);
}
