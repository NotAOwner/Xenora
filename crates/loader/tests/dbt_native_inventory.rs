// SPDX-License-Identifier: GPL-3.0-or-later

//! Native eligibility observed in the checked-in LLVM-assembled guest forms.
//! A guarded form may still use shared semantics for a particular CPU state.

use std::collections::BTreeMap;
use xenora_loader::dbt::{is_guarded_native, is_native, is_translatable};
use xenora_loader::x86_decode::decode;
use xenora_loader::x86_table::{FORMS, Op};

const FIXTURES: [(&str, &str); 8] = [
    ("integer", include_str!("x86/integer.txt")),
    ("vector", include_str!("x86/vector.txt")),
    ("float", include_str!("x86/float.txt")),
    ("avx", include_str!("x86/avx.txt")),
    ("avx_forms", include_str!("x86/avx_forms.txt")),
    ("fma", include_str!("x86/fma.txt")),
    ("avx2", include_str!("x86/avx2.txt")),
    ("f16c", include_str!("x86/f16c.txt")),
];

#[derive(Clone, Copy, Default)]
struct Coverage {
    eligible: usize,
    guarded: usize,
    shared: usize,
    refused: usize,
}

impl Coverage {
    fn record(&mut self, native: bool, guarded: bool, translatable: bool) {
        if native {
            assert!(translatable);
            self.eligible += 1;
            self.guarded += usize::from(guarded);
        } else {
            assert!(!guarded);
            if translatable {
                self.shared += 1;
            } else {
                self.refused += 1;
            }
        }
    }
}

fn report_groups(label: &str, total: usize, groups: &[Coverage]) {
    let native_only = groups
        .iter()
        .filter(|group| group.eligible > 0 && group.shared == 0 && group.refused == 0)
        .count();
    let mixed = groups
        .iter()
        .filter(|group| group.eligible > 0 && group.shared + group.refused > 0)
        .count();
    println!(
        "{label}: {} eligible in observed fixtures ({} native-eligible only, {} mixed), {} observed without eligibility, {} unobserved, {total} total",
        native_only + mixed,
        native_only,
        mixed,
        groups.len() - native_only - mixed,
        total - groups.len(),
    );
}

#[test]
fn checked_in_instruction_forms_report_native_eligibility() {
    const ENTRY: u64 = 0x1000;
    let mut ops = BTreeMap::<&'static str, Coverage>::new();
    let mut forms = BTreeMap::<u16, Coverage>::new();
    let mut total = Coverage::default();
    for (name, fixture) in FIXTURES {
        let mut corpus = Coverage::default();
        for (row, line) in fixture.lines().enumerate() {
            let (hex, _) = line.split_once(" | ").unwrap();
            let bytes: Vec<u8> = hex
                .split_whitespace()
                .map(|byte| u8::from_str_radix(byte, 16).unwrap())
                .collect();
            let instruction = decode(ENTRY, |address| {
                bytes.get((address - ENTRY) as usize).copied().ok_or(())
            })
            .unwrap_or_else(|error| panic!("{name}:{} {error:?}", row + 1));
            assert_eq!(
                usize::from(instruction.len),
                bytes.len(),
                "{name}:{}",
                row + 1
            );
            let native = is_native(&instruction);
            let guarded = is_guarded_native(&instruction);
            let translatable = is_translatable(&instruction);
            for counts in [
                &mut total,
                &mut corpus,
                ops.entry(instruction.op.name()).or_default(),
                forms.entry(instruction.form).or_default(),
            ] {
                counts.record(native, guarded, translatable);
            }
        }
        println!(
            "{name}: {} eligible ({} guarded), {} shared, {} refused",
            corpus.eligible, corpus.guarded, corpus.shared, corpus.refused
        );
    }
    println!(
        "all {} fixture rows: {} eligible ({} guarded), {} shared, {} refused",
        total.eligible + total.shared + total.refused,
        total.eligible,
        total.guarded,
        total.shared,
        total.refused
    );
    report_groups(
        "operation identifiers",
        Op::ALL.len(),
        &ops.values().copied().collect::<Vec<_>>(),
    );
    report_groups(
        "form IDs",
        FORMS.len(),
        &forms.values().copied().collect::<Vec<_>>(),
    );
}
