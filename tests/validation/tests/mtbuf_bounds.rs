// SPDX-License-Identifier: GPL-3.0-or-later

//! Whole-record bounds checks from AMD RDNA 2 ISA guide §8.1.5, Table 35.
//! The load's result is observed by a raw buffer store at a separate address;
//! the store's source is likewise loaded independently of its record index.

#[path = "operand_domains/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "../independent_ref.rs"]
mod independent_ref;

use harness::Case;

fn indexed_load_case(code: &[u8], width: usize) -> Case {
    // The first visible lanes request an oversized index, a complete record,
    // a partially fitting last record, record one, and another oversized index.
    // The complete record contains distinct words; no load result is masked
    // by a matching out-of-range typed store.
    let mut input = vec![((1_u64 << 32) / width as u64) as u32, 2, 4, 1, u32::MAX];
    input.extend((5..4 * width + 1).map(|word| 0x1020_3040 ^ (word as u32 * 0x0101_0101)));
    let mut expected = vec![0; input.len()];
    for (lane, &record) in input.iter().enumerate() {
        let start = u64::from(record) * width as u64;
        if start + width as u64 > input.len() as u64 {
            continue;
        }
        for component in 0..width {
            if let Some(destination) = expected.get_mut(lane * width + component) {
                *destination = input[start as usize + component];
            }
        }
    }
    Case {
        form: "typed load",
        family: "record bounds",
        label: format!("{width} dword indexed load"),
        code: code.to_vec(),
        input,
        expected,
    }
}

fn store_case(code: &[u8], width: usize, wide: bool) -> Case {
    let record = [0xa5a5_0123, 0x1122_3344, 0x5566_7788, 0xabcd_ef01];
    let mut input = record[..width].to_vec();
    input.resize(input.len() + 2 * width + 1, 0xdead_beef);
    let mut expected = vec![0; input.len()];
    if !wide {
        for destination in expected.chunks_exact_mut(width) {
            destination.copy_from_slice(&record[..width]);
        }
    }
    Case {
        form: "typed store",
        family: "record bounds",
        label: format!(
            "{width} dword {} store",
            if wide { "wide" } else { "partial tail" }
        ),
        code: code.to_vec(),
        input,
        expected,
    }
}

fn cases() -> Vec<Case> {
    vec![
        indexed_load_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-indexed-load-xy.bin"),
            2,
        ),
        indexed_load_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-indexed-load-xyzw.bin"),
            4,
        ),
        store_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-bound-store-xy.bin"),
            2,
            false,
        ),
        store_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-bound-store-xyzw.bin"),
            4,
            false,
        ),
        store_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-wide-store-xy.bin"),
            2,
            true,
        ),
        store_case(
            include_bytes!("../../../fixtures/rdna2/mtbuf32-wide-store-xyzw.bin"),
            4,
            true,
        ),
    ]
}

#[test]
fn typed_record_bounds_match_independent_expectations_on_cpu() {
    let cases = cases();
    harness::check_reference(&cases).assert_none("production compiler/reference");
    for case in cases {
        assert_eq!(
            independent_ref::execute(&case.code, &case.input),
            Ok(case.expected),
            "{}",
            case.label
        );
    }
}

#[test]
#[ignore = "requires a native Metal device with API and shader validation"]
fn typed_record_bounds_match_independent_expectations_on_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let cases = cases();
    let (failures, programs) = harness::check_metal_zeroed(&cases);
    failures.assert_none("native Metal disagrees with expected record bounds");
    eprintln!(
        "{} record bounds Metal cases in {programs} programs",
        cases.len()
    );
}
