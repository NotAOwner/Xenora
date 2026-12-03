// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent exact integer witnesses for the existing optional optimization passes.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileOptions, ComputeOutputMemory, ENTRY_POINT, compile_with,
};

#[derive(Clone, Copy, Debug)]
enum Kind {
    BfeU,
    BfeI,
    Bfi,
    AlignBit,
    AlignByte,
    MinI,
    MinU,
    MaxI,
    MaxU,
    MedI,
    MedU,
    ShiftAdd,
    AddShift,
    Add3,
    ShiftOr,
    AndOr,
    Or3,
}

macro_rules! fixture {
    ($kind:ident, $name:literal) => {
        (
            Kind::$kind,
            include_bytes!(concat!(
                "../../../fixtures/rdna2/titan-ternary-opt-fixtures/",
                $name,
                ".bin"
            )) as &[u8],
        )
    };
}
const DYNAMIC: [(Kind, &[u8]); 17] = [
    fixture!(BfeU, "bfe_u32"),
    fixture!(BfeI, "bfe_i32"),
    fixture!(Bfi, "bfi_b32"),
    fixture!(AlignBit, "alignbit_b32"),
    fixture!(AlignByte, "alignbyte_b32"),
    fixture!(MinI, "min3_i32"),
    fixture!(MinU, "min3_u32"),
    fixture!(MaxI, "max3_i32"),
    fixture!(MaxU, "max3_u32"),
    fixture!(MedI, "med3_i32"),
    fixture!(MedU, "med3_u32"),
    fixture!(ShiftAdd, "lshl_add_u32"),
    fixture!(AddShift, "add_lshl_u32"),
    fixture!(Add3, "add3_u32"),
    fixture!(ShiftOr, "lshl_or_b32"),
    fixture!(AndOr, "and_or_b32"),
    fixture!(Or3, "or3_b32"),
];
const CONSTANT: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-ternary-opt-fixtures/constant.bin");
const FLOATING: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-ternary-opt-fixtures/floating-exclusion.bin");
const MASKED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-ternary-opt-fixtures/masked.bin");
const CONSTANT_REUSE: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-ternary-opt-fixtures/constant-reuse.bin");
const OPTIONS: [CompileOptions; 4] = [
    CompileOptions {
        fold_constants: false,
        eliminate_common_subexpressions: false,
    },
    CompileOptions {
        fold_constants: true,
        eliminate_common_subexpressions: false,
    },
    CompileOptions {
        fold_constants: false,
        eliminate_common_subexpressions: true,
    },
    CompileOptions {
        fold_constants: true,
        eliminate_common_subexpressions: true,
    },
];
const LENGTHS: [usize; 7] = [1, 3, 4, 17, 127, 128, 129];
const RECORDS: [[u32; 4]; 12] = [
    [0x89ab_cdef, 33, 31, 32],
    [0x8000_0000, 31, 4, 0],
    [u32::MAX, u32::MAX, u32::MAX, 1],
    [0x1234_5678, 0x89ab_cdef, 4, 7],
    [0x1234_5678, 0x89ab_cdef, 8, 33],
    [0x8000_0000, 0x7fff_ffff, 0x1234_5678, u32::MAX],
    [0x7fff_ffff, 0x8000_0000, u32::MAX, 0],
    [0, 0, 0, 0],
    [1, 32, 33, 64],
    [0x5555_5555, 0xaaaa_aaaa, 0x0f0f_0f0f, 0xf0f0_f0f0],
    [0x8000_0001, 0x7fff_ffff, 1, 0],
    [0xdead_beef, 0x1020_3040, 7, 32],
];
// Independently derived first-record anchors, in fixture order. The first
// result is duplicated, the second reverses B/C, the third changes C to D.
const ANCHORS: [[u32; 3]; 17] = [
    [0x44d5_e6f7, 1, 0],
    [0xc4d5_e6f7, u32::MAX, 0],
    [0x31, 0xf, 0x21],
    [0x1357_9bde, 0x8000_000f, 0x21],
    [0, 0xef00_0000, 0x21],
    [0x89ab_cdef, 0x89ab_cdef, 0x89ab_cdef],
    [0x1f, 0x1f, 0x20],
    [0x21, 0x21, 0x21],
    [0x89ab_cdef, 0x89ab_cdef, 0x89ab_cdef],
    [0x1f, 0x1f, 0x20],
    [0x21, 0x21, 0x21],
    [0x1357_9bfd, 0x8000_0021, 0x1357_9bfe],
    [0, 0x1357_9c1c, 0x89ab_ce10],
    [0x89ab_ce2f, 0x89ab_ce2f, 0x89ab_ce30],
    [0x1357_9bdf, 0x8000_0021, 0x1357_9bfe],
    [0x3f, 0x2f, 0x21],
    [0x89ab_cdff, 0x89ab_cdff, 0x89ab_cdef],
];
// Exact original literal words and their LLVM instruction offsets.
const FOLDED: [(usize, u32); 24] = [
    (0x50, 0x0e),
    (0x68, 0xc4d5_e6f7),
    (0x80, 0),
    (0x98, 1),
    (0xb0, u32::MAX),
    (0xcc, 0x82a4_c6e8),
    (0xe4, 0x2468_acf1),
    (0xfc, 0x89ab_cdef),
    (0x114, 0x1234_5678),
    (0x12c, 0x12),
    (0x144, 0),
    (0x15c, 0x7889_abcd),
    (0x174, 0x8000_0000),
    (0x18c, 0x7fff_ffff),
    (0x1a8, 0x1234_5678),
    (0x1c0, 0x1234_5678),
    (0x1d8, 0x8000_0000),
    (0x1f0, 0x7fff_ffff),
    (0x210, 0x1be0_2466),
    (0x22c, 0xae14_7adf),
    (0x248, 0x37c0_48ce),
    (0x260, 0x7f34_5678),
    (0x278, 0x8baf_cfef),
    (0x290, 0x9fbf_dfff),
];

fn data(len: usize) -> Vec<u32> {
    RECORDS
        .iter()
        .flatten()
        .copied()
        .cycle()
        .take(len)
        .collect()
}

// AMD 70648 §12.12. Use widened arithmetic for the unsigned modulo domain,
// exact signed arithmetic for extracted fields, and sorted values for extrema.
fn result(kind: Kind, a: u32, b: u32, c: u32) -> u32 {
    let (wide_a, wide_b, wide_c) = (u128::from(a), u128::from(b), u128::from(c));
    let (shift, width) = (b % 32, c % 32);
    match kind {
        Kind::BfeU => ((wide_a >> shift) % (1u128 << width)) as u32,
        Kind::BfeI => {
            let field = (i64::from(a as i32) >> shift).rem_euclid(1i64 << width);
            if width != 0 && field >= (1i64 << (width - 1)) {
                (field - (1i64 << width)) as u32
            } else {
                field as u32
            }
        }
        Kind::Bfi => (a & b) | (!a & c),
        Kind::AlignBit => ((wide_a * (1u128 << 32) + wide_b) / (1u128 << width)) as u32,
        Kind::AlignByte if width >= 8 => 0,
        Kind::AlignByte => ((wide_a * (1u128 << 32) + wide_b) / (1u128 << (8 * width))) as u32,
        Kind::ShiftAdd => ((wide_a << shift) + wide_c) as u32,
        Kind::AddShift => ((wide_a + wide_b) << width) as u32,
        Kind::Add3 => (wide_a + wide_b + wide_c) as u32,
        Kind::ShiftOr => ((wide_a << shift) | wide_c) as u32,
        Kind::AndOr => (a & b) | c,
        Kind::Or3 => a | b | c,
        Kind::MinI | Kind::MaxI | Kind::MedI => {
            let mut values = [a as i32, b as i32, c as i32];
            values.sort_unstable();
            values[match kind {
                Kind::MinI => 0,
                Kind::MedI => 1,
                _ => 2,
            }] as u32
        }
        Kind::MinU | Kind::MaxU | Kind::MedU => {
            let mut values = [a, b, c];
            values.sort_unstable();
            values[match kind {
                Kind::MinU => 0,
                Kind::MedU => 1,
                _ => 2,
            }]
        }
    }
}

fn dynamic_expected(kind: Kind, input: &[u32]) -> Vec<u32> {
    let mut output = Vec::with_capacity(input.len());
    for record in input.chunks(4) {
        let read = |i| record.get(i).copied().unwrap_or(0);
        let (a, b, c, d) = (read(0), read(1), read(2), read(3));
        let first = result(kind, a, b, c);
        let values = [first, first, result(kind, a, c, b), result(kind, a, b, d)];
        output.extend_from_slice(&values[..record.len()]);
    }
    output
}

fn constant_reuse_expected(input: &[u32]) -> Vec<u32> {
    let mut output = Vec::with_capacity(input.len());
    for record in input.chunks(4) {
        let a = u64::from(record[0]);
        let values = [
            (a + 3) as u32,
            (a + 3) as u32,
            ((a << 1) | 2) as u32,
            (a + 2) as u32,
        ];
        output.extend_from_slice(&values[..record.len()]);
    }
    output
}

fn masked_expected(input: &[u32]) -> Vec<u32> {
    input
        .iter()
        .enumerate()
        .map(|(lane, &value)| {
            let sum = value.wrapping_add(3);
            if (0xaaaa_aaabu32 >> (lane % 32)) & 1 != 0 {
                (sum ^ 0x2345_6789) ^ (4 ^ 0x4567_89ab)
            } else {
                (0x1234_5678 ^ sum) ^ (0x3456_789a ^ 4)
            }
        })
        .collect()
}

fn ir_has_at(ir: &str, offset: usize, operation: &str) -> bool {
    let prefix = format!("{offset:04x}:");
    ir.lines()
        .any(|line| line.starts_with(&prefix) && line.contains(operation))
}

fn check_cpu(code: &[u8], input: &[u32], expected: &[u32]) {
    assert_eq!(xenora_ref::execute(code, input).unwrap(), expected);
    assert_eq!(independent_ref::execute(code, input).unwrap(), expected);
}

#[test]
fn dynamic_ternaries_reuse_only_the_identical_ordered_expression() {
    let mut default_bytes = 0;
    let mut optimized_bytes = 0;
    for ((kind, code), [a, b, c]) in DYNAMIC.into_iter().zip(ANCHORS) {
        assert_eq!(
            dynamic_expected(kind, &RECORDS[0]),
            [a, a, b, c],
            "{kind:?}"
        );
        for options in OPTIONS {
            let compiled = compile_with(Gfx1030, code, options).unwrap();
            assert_eq!(
                compiled.compute_output,
                Some(ComputeOutputMemory::SharedIndexed)
            );
            assert_eq!(
                compiled.ir.matches("ternary.").count(),
                if options.eliminate_common_subexpressions {
                    3
                } else {
                    4
                },
                "{kind:?}, {options:?}"
            );
            assert_eq!(
                compiled.ir.matches("reuse.u32").count(),
                usize::from(options.eliminate_common_subexpressions)
            );
            assert!(ir_has_at(
                &compiled.ir,
                0x1c,
                if options.eliminate_common_subexpressions {
                    "reuse.u32"
                } else {
                    "ternary."
                }
            ));
            assert!(ir_has_at(&compiled.ir, 0x24, "ternary."));
            assert!(ir_has_at(&compiled.ir, 0x2c, "ternary."));
            if options == OPTIONS[0] {
                default_bytes += compiled.msl.len();
            }
            if options == OPTIONS[2] {
                optimized_bytes += compiled.msl.len();
            }
        }
        for len in LENGTHS {
            let input = data(len);
            let expected = dynamic_expected(kind, &input);
            check_cpu(code, &input, &expected);
        }
    }
    assert!(optimized_bytes < default_bytes);
    eprintln!("17 dynamic fixture MSL sizes: default {default_bytes}, CSE {optimized_bytes} bytes");
}

#[test]
fn equivalent_constant_bits_match_but_operation_and_third_operand_remain_distinct() {
    for options in OPTIONS {
        let compiled = compile_with(Gfx1030, CONSTANT_REUSE, options).unwrap();
        assert_eq!(
            compiled.compute_output,
            Some(ComputeOutputMemory::SharedIndexed)
        );
        assert_eq!(
            compiled.ir.matches("ternary.").count(),
            if options.eliminate_common_subexpressions {
                3
            } else {
                4
            }
        );
        assert_eq!(
            compiled.ir.matches("reuse.u32").count(),
            usize::from(options.eliminate_common_subexpressions)
        );
        assert!(ir_has_at(
            &compiled.ir,
            0x2c,
            if options.eliminate_common_subexpressions {
                "reuse.u32"
            } else {
                "ternary."
            }
        ));
        assert!(ir_has_at(&compiled.ir, 0x34, "ternary."));
        assert!(ir_has_at(&compiled.ir, 0x3c, "ternary."));
    }
    assert_eq!(
        constant_reuse_expected(&[u32::MAX, 0, 0, 0]),
        [2, 2, 0xffff_fffe, 1]
    );
    for len in LENGTHS {
        let input = data(len);
        check_cpu(CONSTANT_REUSE, &input, &constant_reuse_expected(&input));
    }
}

#[test]
fn folds_each_constant_dword_and_preserves_floating_exclusions_and_masks() {
    for options in OPTIONS {
        let constant = compile_with(Gfx1030, CONSTANT, options).unwrap();
        if options.fold_constants {
            for (offset, value) in FOLDED {
                assert!(
                    constant
                        .ir
                        .lines()
                        .any(|line| line.starts_with(&format!("{offset:04x}:"))
                            && line.contains(&format!("const.u32 0x{value:08x}"))),
                    "fold at {offset:#x}: {value:#x}"
                );
            }
            assert_eq!(constant.ir.matches("ternary.").count(), 0);
        }
        if options == OPTIONS[0] {
            assert_eq!(constant.ir.matches("ternary.").count(), 24);
        }
        let floating = compile_with(Gfx1030, FLOATING, options).unwrap();
        assert_eq!(floating.ir.matches("ternary.Med3F32").count(), 2);
        assert_eq!(floating.ir.matches("min3.f16").count(), 2);
        let masked = compile_with(Gfx1030, MASKED, options).unwrap();
        let expected_ternaries = match (
            options.fold_constants,
            options.eliminate_common_subexpressions,
        ) {
            (false, false) => 4,
            (true, false) | (false, true) => 2,
            (true, true) => 1,
        };
        assert_eq!(
            masked.ir.matches("ternary.").count(),
            expected_ternaries,
            "{options:?}"
        );
        assert_eq!(masked.ir.matches("merge.lanes").count(), 4);
        assert!(ir_has_at(
            &masked.ir,
            0x54,
            if options.eliminate_common_subexpressions {
                "reuse.u32"
            } else {
                "ternary."
            }
        ));
        assert!(ir_has_at(
            &masked.ir,
            0x5c,
            if options.fold_constants {
                "const.u32 0x00000004"
            } else if options.eliminate_common_subexpressions {
                "reuse.u32"
            } else {
                "ternary."
            }
        ));
        eprintln!(
            "Constant fixture {options:?}: {} MSL bytes",
            constant.msl.len()
        );
    }
    assert_eq!(
        masked_expected(&[0, 0, 0]),
        [0x6622_ee25, 0x6622_ee25, 0x2662_2ee5]
    );
    for len in [1, 33, 67] {
        let input = data(len);
        check_cpu(CONSTANT, &input, &vec![0; len]);
        check_cpu(FLOATING, &input, &vec![0; len]);
        check_cpu(MASKED, &input, &masked_expected(&input));
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn all_four_optimizer_configs_match_native_known_answers() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().unwrap();
    for (kind, code) in DYNAMIC {
        for options in OPTIONS {
            let compiled = compile_with(Gfx1030, code, options).unwrap();
            assert_eq!(
                compiled.compute_output,
                Some(ComputeOutputMemory::SharedIndexed)
            );
            for len in LENGTHS {
                let input = data(len);
                assert_eq!(
                    gpu.run_words_zeroed(&compiled.msl, ENTRY_POINT, &input)
                        .unwrap(),
                    dynamic_expected(kind, &input),
                    "{kind:?}, {options:?}, len={len}"
                );
            }
        }
    }
    for options in OPTIONS {
        let compiled = compile_with(Gfx1030, CONSTANT_REUSE, options).unwrap();
        for len in LENGTHS {
            let input = data(len);
            assert_eq!(
                gpu.run_words_zeroed(&compiled.msl, ENTRY_POINT, &input)
                    .unwrap(),
                constant_reuse_expected(&input)
            );
        }
    }
    for code in [CONSTANT, FLOATING, MASKED] {
        for options in OPTIONS {
            let compiled = compile_with(Gfx1030, code, options).unwrap();
            assert_eq!(
                compiled.compute_output,
                Some(ComputeOutputMemory::LaneLocal)
            );
            for len in [1, 33, 67] {
                let input = data(len);
                let expected = if code == MASKED {
                    masked_expected(&input)
                } else {
                    vec![0; len]
                };
                assert_eq!(
                    gpu.run_words(&compiled.msl, ENTRY_POINT, &input).unwrap(),
                    expected,
                    "{options:?}, len={len}"
                );
            }
        }
    }
}
