// SPDX-License-Identifier: GPL-3.0-or-later

//! Mixed VOP2/VOP3 two-limb arithmetic under lane-derived EXEC.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileOptions, ComputeOutputMemory, ENTRY_POINT, compile_with,
};

const ADD: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-carry-chain-fixtures/mixed-add.bin");
const SUB: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-carry-chain-fixtures/mixed-sub.bin");
const CONSTANT: u64 = 0xffff_fffe_8000_0001;
const SENTINEL: u32 = 0x1234_5678;
const LENGTHS: [usize; 17] = [
    1, 2, 3, 4, 5, 16, 31, 32, 33, 127, 128, 129, 130, 131, 132, 133, 257,
];
const RECORDS: [[u32; 4]; 12] = [
    [0, 0, 1, 0],
    [0x7fff_ffff, u32::MAX, 1, 0],
    [u32::MAX, u32::MAX, 1, 0],
    [0x8000_0001, 0xffff_fffe, 0, 0],
    [0x8000_0000, 0xffff_fffe, 1, 0],
    [0x8000_0001, 0xffff_fffe, 1, 0],
    [0x8000_0002, 0xffff_fffe, 1, 0],
    [0, u32::MAX, 1, 0],
    [u32::MAX, 0, 0, 0],
    [1, 0x8000_0000, u32::MAX, 0],
    [0x7fff_fffe, 1, 1, 0],
    [0x0123_4567, 0x89ab_cdef, 0, 0],
];

#[derive(Clone, Copy, Debug)]
enum Arithmetic {
    Add,
    Sub,
}

const PROGRAMS: [(Arithmetic, &[u8]); 2] = [(Arithmetic::Add, ADD), (Arithmetic::Sub, SUB)];

const OPTIONS: [(&str, CompileOptions); 2] = [
    (
        "default",
        CompileOptions {
            fold_constants: false,
            eliminate_common_subexpressions: false,
        },
    ),
    (
        "fold and CSE",
        CompileOptions {
            fold_constants: true,
            eliminate_common_subexpressions: true,
        },
    ),
];

fn input(len: usize, pattern: usize) -> Vec<u32> {
    (0..len)
        .map(|i| {
            let record = RECORDS[(i / 4 + 5 * pattern) % RECORDS.len()];
            match (i % 4, pattern) {
                (2, 1) => u32::from(record[2] == 0), // complementary selectors
                (2, 2) => 0,                         // empty EXEC
                (component, _) => record[component],
            }
        })
        .collect()
}

// Only lane 31 and the next wave's lane 0 are active. The chosen limbs
// carry and borrow at both steps, including the high borrow on equality.
fn boundary_input() -> Vec<u32> {
    let mut data = vec![0; 132];
    for record in data[124..].as_chunks_mut::<4>().0 {
        *record = [0x7fff_ffff, 0xffff_fffe, 1, 0];
    }
    data
}

fn inputs() -> Vec<(String, Vec<u32>)> {
    let mut cases = Vec::new();
    for len in LENGTHS {
        for pattern in 0..3 {
            cases.push((format!("len={len}, pattern={pattern}"), input(len, pattern)));
        }
    }
    cases.push(("lane 31 and next-wave lane 0".into(), boundary_input()));
    cases
}

// Derive whole-width arithmetic independently of the two limb operations.
// Each output record occupies four words at 4*lane. The unbacked part of a
// final record reads zero and drops its stores. Every wholly unbacked record
// has a zero selector, so it contributes no bits to either wave mask.
fn expected(data: &[u32], arithmetic: Arithmetic) -> Vec<u32> {
    let mut out = Vec::with_capacity(data.len());
    for wave in data.chunks(32 * 4) {
        let mut low_mask = 0u32;
        let mut high_mask = 0u32;
        let mut records = Vec::new();
        for (lane, words) in wave.chunks(4).enumerate() {
            let read = |i| words.get(i).copied().unwrap_or(0);
            let low = read(0);
            let high = read(1);
            let active = read(2) != 0;
            let original = u64::from(low) | (u64::from(high) << 32);
            let result = if active {
                let (result, flag) = match arithmetic {
                    Arithmetic::Add => original.overflowing_add(CONSTANT),
                    Arithmetic::Sub => original.overflowing_sub(CONSTANT),
                };
                let low_flag = match arithmetic {
                    Arithmetic::Add => low.overflowing_add(CONSTANT as u32).1,
                    Arithmetic::Sub => low.overflowing_sub(CONSTANT as u32).1,
                };
                low_mask |= u32::from(low_flag) << lane;
                high_mask |= u32::from(flag) << lane;
                result
            } else {
                original
            };
            records.push((result, active, words.len()));
        }
        for (result, active, len) in records {
            let record = [
                result as u32,
                (result >> 32) as u32,
                if active { low_mask } else { SENTINEL },
                high_mask,
            ];
            out.extend_from_slice(&record[..len]);
        }
    }
    out
}

#[test]
fn mixed_carry_chain_matches_independent_known_answers() {
    let anchor: Vec<_> = RECORDS[..4].iter().flatten().copied().collect();
    const ADD_ANCHOR: [u32; 16] = [
        0x8000_0001,
        0xffff_fffe,
        6,
        6,
        0,
        0xffff_fffe,
        6,
        6,
        0x8000_0000,
        0xffff_fffe,
        6,
        6,
        0x8000_0001,
        0xffff_fffe,
        SENTINEL,
        6,
    ];
    const SUB_ANCHOR: [u32; 16] = [
        0x7fff_ffff,
        1,
        3,
        1,
        0xffff_fffe,
        0,
        3,
        1,
        0x7fff_fffe,
        1,
        3,
        1,
        0x8000_0001,
        0xffff_fffe,
        SENTINEL,
        1,
    ];
    assert_eq!(expected(&anchor, Arithmetic::Add), ADD_ANCHOR);
    assert_eq!(expected(&anchor, Arithmetic::Sub), SUB_ANCHOR);
    let edge = boundary_input();
    let add_edge = expected(&edge, Arithmetic::Add);
    let sub_edge = expected(&edge, Arithmetic::Sub);
    assert_eq!(&add_edge[..4], &[0, 0, SENTINEL, 0x8000_0000]);
    assert_eq!(&sub_edge[..4], &[0, 0, SENTINEL, 0x8000_0000]);
    assert_eq!(
        &add_edge[124..],
        &[
            0,
            0xffff_fffd,
            0x8000_0000,
            0x8000_0000,
            0,
            0xffff_fffd,
            1,
            1
        ]
    );
    assert_eq!(
        &sub_edge[124..],
        &[
            0xffff_fffe,
            u32::MAX,
            0x8000_0000,
            0x8000_0000,
            0xffff_fffe,
            u32::MAX,
            1,
            1
        ]
    );
    for (arithmetic, code) in PROGRAMS {
        for (label, options) in OPTIONS {
            let shader = compile_with(Gfx1030, code, options).expect(label);
            assert_eq!(
                shader.compute_output,
                Some(ComputeOutputMemory::SharedIndexed)
            );
        }
        for (label, data) in inputs() {
            let known = expected(&data, arithmetic);
            assert_eq!(
                xenora_ref::execute(code, &data).unwrap(),
                known,
                "production: {arithmetic:?}, {label}"
            );
            assert_eq!(
                independent_ref::execute(code, &data).unwrap(),
                known,
                "independent: {arithmetic:?}, {label}"
            );
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn mixed_carry_chain_matches_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().expect("native Metal device");
    for (arithmetic, code) in PROGRAMS {
        for (option_label, options) in OPTIONS {
            let shader = compile_with(Gfx1030, code, options).expect(option_label);
            assert_eq!(
                shader.compute_output,
                Some(ComputeOutputMemory::SharedIndexed)
            );
            for (label, data) in inputs() {
                let actual = gpu
                    .run_words_zeroed(&shader.msl, ENTRY_POINT, &data)
                    .unwrap();
                assert_eq!(
                    actual,
                    expected(&data, arithmetic),
                    "{arithmetic:?}, {option_label}, {label}"
                );
            }
        }
    }
}
