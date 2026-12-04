// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact optional binary32 rounding-to-integral folds.
#[path = "../independent_ref.rs"]
mod independent_ref;

use std::cmp::Ordering;
use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, CompileOptions, ENTRY_POINT, compile_with,
};

macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../fixtures/rdna2/titan-round-opt-fixtures/",
            $name,
            ".bin"
        ))
        .as_slice()
    };
}
const CONSTANT: &[u8] = fixture!("constant");
const DYNAMIC: &[u8] = fixture!("dynamic");
const MASKED: &[u8] = fixture!("masked");
const DIRECT: &[u8] = fixture!("direct");
const HALF: &[u8] = fixture!("half");
const SIGN: u32 = 0x8000_0000;
const INF: u32 = 0x7f80_0000;
const FRAC: u32 = 0x007f_ffff;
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
// Independent literal results: truncation, floor, ceiling, nearest-even.
const ANCHORS: [(u32, [u32; 4]); 31] = [
    (0, [0; 4]),
    (SIGN, [SIGN; 4]),
    (1, [0, 0, 0x3f80_0000, 0]),
    (SIGN | 1, [SIGN, 0xbf80_0000, SIGN, SIGN]),
    (0x3eff_ffff, [0, 0, 0x3f80_0000, 0]),
    (0x3f00_0000, [0, 0, 0x3f80_0000, 0]),
    (0x3f00_0001, [0, 0, 0x3f80_0000, 0x3f80_0000]),
    (0x3f7f_ffff, [0, 0, 0x3f80_0000, 0x3f80_0000]),
    (0xbeff_ffff, [SIGN, 0xbf80_0000, SIGN, SIGN]),
    (0xbf00_0000, [SIGN, 0xbf80_0000, SIGN, SIGN]),
    (0xbf00_0001, [SIGN, 0xbf80_0000, SIGN, 0xbf80_0000]),
    (0xbf7f_ffff, [SIGN, 0xbf80_0000, SIGN, 0xbf80_0000]),
    (
        0x3f80_0001,
        [0x3f80_0000, 0x3f80_0000, 0x4000_0000, 0x3f80_0000],
    ),
    (
        0xbf80_0001,
        [0xbf80_0000, 0xc000_0000, 0xbf80_0000, 0xbf80_0000],
    ),
    (
        0x3fc0_0000,
        [0x3f80_0000, 0x3f80_0000, 0x4000_0000, 0x4000_0000],
    ),
    (
        0xbfc0_0000,
        [0xbf80_0000, 0xc000_0000, 0xbf80_0000, 0xc000_0000],
    ),
    (
        0x4020_0000,
        [0x4000_0000, 0x4000_0000, 0x4040_0000, 0x4000_0000],
    ),
    (
        0xc020_0000,
        [0xc000_0000, 0xc040_0000, 0xc000_0000, 0xc000_0000],
    ),
    (
        0x4020_0001,
        [0x4000_0000, 0x4000_0000, 0x4040_0000, 0x4040_0000],
    ),
    (
        0xc020_0001,
        [0xc000_0000, 0xc040_0000, 0xc000_0000, 0xc040_0000],
    ),
    (
        0x4aff_fffd,
        [0x4aff_fffc, 0x4aff_fffc, 0x4aff_fffe, 0x4aff_fffc],
    ),
    (0x4aff_fffe, [0x4aff_fffe; 4]),
    (
        0x4aff_ffff,
        [0x4aff_fffe, 0x4aff_fffe, 0x4b00_0000, 0x4b00_0000],
    ),
    (
        0xcaff_fffd,
        [0xcaff_fffc, 0xcaff_fffe, 0xcaff_fffc, 0xcaff_fffc],
    ),
    (
        0xcaff_ffff,
        [0xcaff_fffe, 0xcb00_0000, 0xcaff_fffe, 0xcb00_0000],
    ),
    (0x4b00_0000, [0x4b00_0000; 4]),
    (0xcb00_0000, [0xcb00_0000; 4]),
    (0x7f7f_ffff, [0x7f7f_ffff; 4]),
    (0xff7f_ffff, [0xff7f_ffff; 4]),
    (INF, [INF; 4]),
    (SIGN | INF, [SIGN | INF; 4]),
];
const NANS: [u32; 6] = [
    0x7f80_0001,
    0x7fc0_1234,
    0x7fff_ffff,
    0xff80_0001,
    0xffc0_1234,
    0xffff_ffff,
];

// Independently decode the magnitude into an integer quotient and exact
// remainder. The integral result is at most 2^23 in the nontrivial domain.
fn expected(form: usize, bits: u32) -> Option<u32> {
    let magnitude = bits & !SIGN;
    let sign = bits & SIGN;
    if magnitude > INF {
        return None;
    }
    if magnitude >= 0x4b00_0000 || magnitude == 0 {
        return Some(bits);
    }
    let exponent = magnitude >> 23;
    let (whole, fractional, half_order) = if exponent < 127 {
        (0, true, magnitude.cmp(&0x3f00_0000))
    } else {
        let shift = 150 - exponent;
        let significand = (magnitude & FRAC) | (1 << 23);
        let remainder = significand & ((1 << shift) - 1);
        (
            significand >> shift,
            remainder != 0,
            remainder.cmp(&(1 << (shift - 1))),
        )
    };
    let increment = match form {
        0 => false,
        1 => sign != 0 && fractional,
        2 => sign == 0 && fractional,
        3 => half_order == Ordering::Greater || (half_order == Ordering::Equal && whole & 1 != 0),
        _ => unreachable!(),
    };
    let integer = whole + u32::from(increment);
    if integer == 0 {
        return Some(sign);
    }
    let high = integer.ilog2();
    Some(sign | (((high + 126) << 23) + (integer << (23 - high))))
}

fn inputs() -> Vec<u32> {
    let mut result: Vec<_> = ANCHORS.iter().map(|(word, _)| *word).collect();
    for exponent in 0..=254 {
        for sign in [0, SIGN] {
            for fraction in [0, 1, 0x003f_ffff, 0x0040_0000, FRAC - 1, FRAC] {
                result.push(sign | exponent << 23 | fraction);
            }
        }
    }
    result
}
fn regs() -> impl Iterator<Item = u8> {
    (10..=13).chain(30..=33)
}
fn form(reg: u8) -> usize {
    usize::from(if reg < 30 { reg - 10 } else { reg - 30 })
}
fn literal(word: u32) -> Vec<u8> {
    assert_eq!(&CONSTANT[4..8], &0x1234_5678u32.to_le_bytes());
    let mut result = CONSTANT.to_vec();
    result[4..8].copy_from_slice(&word.to_le_bytes());
    result
}
fn observe(code: &[u8], reg: u8) -> Vec<u8> {
    let offset = code.len() - 16;
    assert_eq!(
        &code[offset..offset + 8],
        &[0, 0x20, 0x70, 0xe0, 0, 10, 1, 0x80]
    );
    let mut result = code.to_vec();
    result[offset + 5] = reg;
    result
}
fn ir_at(ir: &str, offset: usize, token: &str) -> bool {
    ir.lines()
        .any(|line| line.starts_with(&format!("{offset:04x}:")) && line.contains(token))
}
fn round_offset(disassembly: &str, reg: u8) -> usize {
    let dest = format!(" v{reg},");
    let line = disassembly
        .lines()
        .find(|line| {
            [
                ": v_trunc_f32",
                ": v_floor_f32",
                ": v_ceil_f32",
                ": v_rndne_f32",
            ]
            .iter()
            .any(|name| line.contains(name))
                && line.contains(&dest)
        })
        .unwrap();
    usize::from_str_radix(line.split_once(':').unwrap().0, 16).unwrap()
}
fn round_count(ir: &str) -> usize {
    ["trunc.f32", "floor.f32", "ceil.f32", "rndne.f32"]
        .iter()
        .map(|token| ir.matches(token).count())
        .sum()
}

#[test]
fn independently_derived_literal_rounding_words() {
    for (word, row) in ANCHORS {
        for (form, answer) in row.into_iter().enumerate() {
            assert_eq!(
                expected(form, word),
                Some(answer),
                "word={word:08x} form={form}"
            );
        }
    }
    for word in NANS {
        for form in 0..4 {
            assert_eq!(expected(form, word), None);
        }
    }
}

#[test]
fn exact_folded_matrix_and_dynamic_cse_preserve_mask_history() {
    let baseline = compile_with(Gfx1030, CONSTANT, OPTIONS[0]).unwrap();
    let offsets: Vec<_> = regs()
        .map(|reg| (reg, round_offset(&baseline.disassembly, reg)))
        .collect();
    for word in inputs() {
        for options in [OPTIONS[1], OPTIONS[3]] {
            let shader = compile_with(Gfx1030, &literal(word), options).unwrap();
            for &(reg, offset) in &offsets {
                assert!(
                    ir_at(
                        &shader.ir,
                        offset,
                        &format!("const.u32 0x{:08x}", expected(form(reg), word).unwrap())
                    ),
                    "{word:08x} reg={reg} {options:?}"
                );
            }
        }
    }
    for options in OPTIONS {
        let constant = compile_with(Gfx1030, CONSTANT, options).unwrap();
        let dynamic = compile_with(Gfx1030, DYNAMIC, options).unwrap();
        let masked = compile_with(Gfx1030, MASKED, options).unwrap();
        let direct = compile_with(Gfx1030, DIRECT, options).unwrap();
        let half = compile_with(Gfx1030, HALF, options).unwrap();
        assert_eq!(
            round_count(&constant.ir),
            if options.fold_constants {
                0
            } else if options.eliminate_common_subexpressions {
                4
            } else {
                8
            }
        );
        for reg in 30..=33 {
            assert_eq!(
                ir_at(
                    &dynamic.ir,
                    round_offset(&dynamic.disassembly, reg),
                    "reuse.u32"
                ),
                options.eliminate_common_subexpressions
            );
        }
        assert_eq!(masked.ir.matches("merge.lanes").count(), 2);
        assert_eq!(
            round_count(&direct.ir),
            if options.fold_constants { 0 } else { 4 }
        );
        assert_eq!(
            ["trunc.f16", "floor.f16", "ceil.f16", "rndne.f16"]
                .iter()
                .map(|token| half.ir.matches(token).count())
                .sum::<usize>(),
            4
        );
        if options.fold_constants {
            for (reg, word) in [
                (10, SIGN),
                (11, 0xbf80_0000),
                (12, 0x3f80_0000),
                (13, 0x4000_0000),
            ] {
                assert!(ir_at(
                    &direct.ir,
                    round_offset(&direct.disassembly, reg),
                    &format!("const.u32 0x{word:08x}")
                ));
            }
        }
        eprintln!(
            "{options:?}: MSL bytes {}/{}/{}/{}",
            constant.msl.len(),
            dynamic.msl.len(),
            masked.msl.len(),
            half.msl.len()
        );
    }
}

#[test]
fn nan_rounds_remain_in_msl_and_reference_refusals_remain() {
    for word in NANS {
        let code = literal(word);
        for options in OPTIONS {
            let shader = compile_with(Gfx1030, &code, options).unwrap();
            assert_eq!(
                round_count(&shader.ir),
                if options.eliminate_common_subexpressions {
                    4
                } else {
                    8
                }
            );
        }
        assert_eq!(xenora_ref::execute(&code, &[0]).unwrap_err().offset, 8);
        assert!(
            independent_ref::execute(&code, &[0])
                .unwrap_err()
                .starts_with("0x8:")
        );
    }
    for (code, offset) in [
        (fixture!("unsupported-modifier"), 8),
        (fixture!("unsupported-inline"), 0),
    ] {
        for options in OPTIONS {
            assert!(
                matches!(compile_with(Gfx1030,code,options),Err(CompileError::Decode(error)) if error.offset==offset)
            );
        }
        assert_eq!(xenora_ref::execute(code, &[0]).unwrap_err().offset, offset);
        assert!(
            independent_ref::execute(code, &[0])
                .unwrap_err()
                .starts_with(&format!("{offset:#x}:"))
        );
    }
}

#[derive(Debug)]
struct Case {
    code: Vec<u8>,
    input: Vec<u32>,
    answer: Vec<u32>,
}
fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for (word, row) in ANCHORS {
        for reg in regs() {
            cases.push(Case {
                code: observe(&literal(word), reg),
                input: vec![0],
                answer: vec![row[form(reg)]],
            });
        }
    }
    let words = inputs();
    for reg in regs().chain([2]) {
        let answer = words
            .iter()
            .map(|&word| expected(if reg == 2 { 3 } else { form(reg) }, word).unwrap())
            .collect();
        cases.push(Case {
            code: observe(DYNAMIC, reg),
            input: words.clone(),
            answer,
        });
    }
    for size in [1, 33, 97] {
        for reg in [10, 11] {
            let answer = (0..size)
                .map(|i| {
                    if matches!(i % 32, 0 | 31) == (reg == 10) {
                        SIGN
                    } else if reg == 10 {
                        0x1234_5678
                    } else {
                        0x8765_4321
                    }
                })
                .collect();
            cases.push(Case {
                code: observe(MASKED, reg),
                input: vec![0; size],
                answer,
            });
        }
    }
    for (code, answers) in [
        (DIRECT, [SIGN, 0xbf80_0000, 0x3f80_0000, 0x4000_0000]),
        (HALF, [0x3c00, 0x3c00, 0x4000, 0x4000]),
    ] {
        for (index, answer) in answers.into_iter().enumerate() {
            cases.push(Case {
                code: observe(code, index as u8 + 10),
                input: vec![0; 33],
                answer: vec![answer; 33],
            });
        }
    }
    cases
}
#[test]
fn all_rounding_cases_match_both_cpu_references() {
    let cases = cases();
    let mut words = 0;
    for case in &cases {
        assert_eq!(
            xenora_ref::execute(&case.code, &case.input).unwrap(),
            case.answer
        );
        assert_eq!(
            independent_ref::execute(&case.code, &case.input).unwrap(),
            case.answer
        );
        words += case.input.len();
    }
    eprintln!(
        "{} CPU cases, {words} exact words per interpreter",
        cases.len()
    );
}
#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn all_rounding_optimizer_modes_match_exact_native_words() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let cases = cases();
    let mut words = 0;
    for options in OPTIONS {
        for case in &cases {
            let shader = compile_with(Gfx1030, &case.code, options).unwrap();
            let result = gpu
                .run_words(&shader.msl, ENTRY_POINT, &case.input)
                .unwrap();
            assert_eq!(
                result,
                case.answer,
                "{options:?}, {} words",
                case.input.len()
            );
            words += case.input.len();
        }
    }
    eprintln!(
        "{} native dispatches, {words} exact words on {}",
        4 * cases.len(),
        gpu.device_name()
    );
}
