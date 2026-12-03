// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact optional conversion folds and independent native readback.
#[path = "../independent_ref.rs"]
mod independent_ref;

use std::cmp::Ordering;
use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, CompileOptions, ENTRY_POINT, compile_with,
};

const CONSTANT: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/constant.bin");
const DYNAMIC: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/dynamic.bin");
const MASKED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/masked.bin");
const HALF: &[u8] = include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/half.bin");
const DIRECT: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/direct.bin");
const DIRECT_ANSWERS: [u32; 7] = [
    0x4b80_0000,
    0xc180_0000,
    0x4f00_0001,
    u32::MAX,
    u32::MAX,
    0,
    0xbf00_0000,
];
const SIGN: u32 = 0x8000_0000;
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
const NIBBLE: [u32; 16] = [
    0,
    0x3d80_0000,
    0x3e00_0000,
    0x3e40_0000,
    0x3e80_0000,
    0x3ea0_0000,
    0x3ec0_0000,
    0x3ee0_0000,
    0xbf00_0000,
    0xbee0_0000,
    0xbec0_0000,
    0xbea0_0000,
    0xbe80_0000,
    0xbe40_0000,
    0xbe00_0000,
    0xbd80_0000,
];
const SOURCES: [u32; 41] = [
    0,
    1,
    SIGN,
    SIGN | 1,
    0x00ff_ffff,
    0x0100_0000,
    0x0100_0001,
    0x0100_0002,
    0x0100_0003,
    0xfeff_ffff,
    0xfeff_fffd,
    0x7fff_ffbf,
    0x7fff_ffc0,
    0x7fff_ffff,
    0x8000_007f,
    0x8000_0080,
    0x8000_0081,
    0xffff_ffff,
    0x80ff_7f01,
    0xf123_4568,
    0xffff_ff7f,
    0xffff_ff80,
    0x3eff_ffff,
    0x3f00_0000,
    0x3f00_0001,
    0xbeff_ffff,
    0xbf00_0000,
    0xbf00_0001,
    0x3fbf_ffff,
    0x3fc0_0000,
    0xbfc0_0001,
    0x4b00_0001,
    0xcb00_0001,
    0x4eff_ffff,
    0x4f00_0000,
    0xceff_ffff,
    0xcf00_0000,
    0x4f7f_ffff,
    0x4f80_0000,
    0x7f80_0000,
    0xff80_0000,
];

// Independent normalization and round-to-nearest-even, using integer words.
fn integer_float(magnitude: u32, negative: bool) -> u32 {
    if magnitude == 0 {
        return 0;
    }
    let exponent = magnitude.ilog2();
    let rounded = if exponent <= 23 {
        magnitude << (23 - exponent)
    } else {
        let width = exponent - 23;
        let quotient = magnitude >> width;
        let remainder = magnitude & ((1 << width) - 1);
        let half = 1 << (width - 1);
        quotient + u32::from(remainder > half || (remainder == half && quotient & 1 != 0))
    };
    (if negative { SIGN } else { 0 }) | (((exponent + 126) << 23) + rounded)
}

// Decode an IEEE binary32 magnitude as an integer quotient and exact
// fractional remainder. No host floating-point conversion is used.
fn float_integer(bits: u32, form: usize) -> u32 {
    let negative = bits & SIGN != 0;
    let exponent = (bits >> 23) & 255;
    let fraction = bits & FRAC;
    if exponent == 255 && fraction != 0 {
        return 0;
    }
    if form == 7 && negative {
        return 0;
    }
    let magnitude = u64::from(fraction | if exponent == 0 { 0 } else { 1 << 23 });
    let (whole, fractional, half_order) = if exponent >= 159 {
        (1u64 << 32, false, Ordering::Less)
    } else if exponent >= 150 {
        (magnitude << (exponent - 150), false, Ordering::Less)
    } else {
        let shift = 150 - exponent.max(1);
        if shift > 24 {
            (0, magnitude != 0, Ordering::Less)
        } else {
            let remainder = magnitude & ((1u64 << shift) - 1);
            (
                magnitude >> shift,
                remainder != 0,
                remainder.cmp(&(1u64 << (shift - 1))),
            )
        }
    };
    let away = match form {
        9 => half_order == Ordering::Greater || (half_order == Ordering::Equal && !negative),
        10 => negative && fractional,
        _ => false,
    };
    let rounded = whole + u64::from(away);
    if form == 7 {
        return rounded.min(u64::from(u32::MAX)) as u32;
    }
    if negative {
        0u32.wrapping_sub(rounded.min(1 << 31) as u32)
    } else {
        rounded.min(0x7fff_ffff) as u32
    }
}

fn expected(form: usize, word: u32) -> u32 {
    match form {
        0 => integer_float((word as i32).unsigned_abs(), word & SIGN != 0),
        1 => integer_float(word, false),
        2..=5 => integer_float((word >> ((form - 2) * 8)) & 255, false),
        6 => NIBBLE[(word & 15) as usize],
        7..=10 => float_integer(word, form),
        _ => unreachable!(),
    }
}

fn all_words() -> Vec<u32> {
    let mut result = SOURCES.to_vec();
    for exp in 0..=255 {
        for sign in [0, SIGN] {
            for frac in [0, 1, 0x003f_ffff, 0x0040_0000, FRAC - 1, FRAC] {
                result.push(sign | exp << 23 | frac);
            }
        }
    }
    // Exhaust byte and nibble values independently, with upper bits varied.
    result.extend((0..=255u32).map(|byte| byte.wrapping_mul(0x0101_0101)));
    result
}

fn literal(word: u32) -> Vec<u8> {
    assert_eq!(&CONSTANT[4..8], &0x1234_5678u32.to_le_bytes());
    let mut code = CONSTANT.to_vec();
    code[4..8].copy_from_slice(&word.to_le_bytes());
    code
}

fn observe(code: &[u8], register: u8) -> Vec<u8> {
    let offset = code.len() - 16;
    assert_eq!(
        &code[offset..offset + 8],
        &[0, 0x20, 0x70, 0xe0, 0, 10, 1, 0x80]
    );
    let mut result = code.to_vec();
    result[offset + 5] = register;
    result
}

fn conversion_registers() -> impl Iterator<Item = u8> {
    (10..=20).chain(30..=35).chain(39..=40)
}
fn form(register: u8) -> usize {
    usize::from(if register < 30 {
        register - 10
    } else {
        register - 30
    })
}

#[test]
fn independent_integer_oracle_matches_literal_anchors() {
    for (word, row) in [
        (0, [0, 0, 0, 0, 0, 0, 0]),
        (
            0x0100_0001,
            [
                0x4b80_0000,
                0x4b80_0000,
                0x3f80_0000,
                0,
                0,
                0x3f80_0000,
                0x3d80_0000,
            ],
        ),
        (
            0x0100_0003,
            [
                0x4b80_0002,
                0x4b80_0002,
                0x4040_0000,
                0,
                0,
                0x3f80_0000,
                0x3e40_0000,
            ],
        ),
        (
            0x7fff_ffff,
            [
                0x4f00_0000,
                0x4f00_0000,
                0x437f_0000,
                0x437f_0000,
                0x437f_0000,
                0x42fe_0000,
                0xbd80_0000,
            ],
        ),
        (SIGN, [0xcf00_0000, 0x4f00_0000, 0, 0, 0, 0x4300_0000, 0]),
        (
            u32::MAX,
            [
                0xbf80_0000,
                0x4f80_0000,
                0x437f_0000,
                0x437f_0000,
                0x437f_0000,
                0x437f_0000,
                0xbd80_0000,
            ],
        ),
        (
            0x80ff_7f01,
            [
                0xcefe_0102,
                0x4f00_ff7f,
                0x3f80_0000,
                0x42fe_0000,
                0x437f_0000,
                0x4300_0000,
                0x3d80_0000,
            ],
        ),
        (
            0xf123_4568,
            [
                0xcd6d_cbaa,
                0x4f71_2345,
                0x42d0_0000,
                0x428a_0000,
                0x420c_0000,
                0x4371_0000,
                0xbf00_0000,
            ],
        ),
    ] {
        for (form, answer) in row.into_iter().enumerate() {
            assert_eq!(expected(form, word), answer, "{word:08x} form={form}");
        }
    }
    for (word, answer) in [
        (0x8000_007f, 0x4f00_0000),
        (0x8000_0080, 0x4f00_0000),
        (0x8000_0081, 0x4f00_0001),
    ] {
        assert_eq!(expected(1, word), answer);
    }
    // Columns U32 trunc, I32 trunc, I32 nearest ties +infinity, I32 floor.
    for (word, row) in [
        (0, [0, 0, 0, 0]),
        (SIGN, [0, 0, 0, 0]),
        (1, [0, 0, 0, 0]),
        (SIGN | 1, [0, 0, 0, u32::MAX]),
        (0x3eff_ffff, [0, 0, 0, 0]),
        (0x3f00_0000, [0, 0, 1, 0]),
        (0x3f00_0001, [0, 0, 1, 0]),
        (0xbeff_ffff, [0, 0, 0, u32::MAX]),
        (0xbf00_0000, [0, 0, 0, u32::MAX]),
        (0xbf00_0001, [0, 0, u32::MAX, u32::MAX]),
        (0x3fbf_ffff, [1, 1, 1, 1]),
        (0x3fc0_0000, [1, 1, 2, 1]),
        (0xbfc0_0000, [0, u32::MAX, u32::MAX, 0xffff_fffe]),
        (0xbfc0_0001, [0, u32::MAX, 0xffff_fffe, 0xffff_fffe]),
        (0x4b00_0001, [0x0080_0001; 4]),
        (0xcb00_0001, [0, 0xff7f_ffff, 0xff7f_ffff, 0xff7f_ffff]),
        (0x4eff_ffff, [0x7fff_ff80; 4]),
        (
            0x4f00_0000,
            [0x8000_0000, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff],
        ),
        (0xceff_ffff, [0, 0x8000_0080, 0x8000_0080, 0x8000_0080]),
        (0xcf00_0000, [0, SIGN, SIGN, SIGN]),
        (
            0x4f7f_ffff,
            [0xffff_ff00, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff],
        ),
        (
            0x4f80_0000,
            [u32::MAX, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff],
        ),
        (
            0x7f80_0000,
            [u32::MAX, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff],
        ),
        (0xff80_0000, [0, SIGN, SIGN, SIGN]),
        (0x7f80_0001, [0; 4]),
        (0xffc0_1234, [0; 4]),
    ] {
        for (form, answer) in row.into_iter().enumerate() {
            assert_eq!(expected(form + 7, word), answer, "{word:08x} form={form}");
        }
    }
}

fn ir_at(ir: &str, offset: usize, token: &str) -> bool {
    ir.lines()
        .any(|line| line.starts_with(&format!("{offset:04x}:")) && line.contains(token))
}

fn conversion_offset(disassembly: &str, register: u8) -> usize {
    let destination = format!(" v{register},");
    let line = disassembly
        .lines()
        .find(|line| line.contains(": v_cvt_") && line.contains(&destination))
        .unwrap();
    usize::from_str_radix(line.split_once(':').unwrap().0, 16).unwrap()
}

#[test]
fn all_constant_words_fold_to_exact_dwords_and_preserve_masks() {
    let original = compile_with(Gfx1030, CONSTANT, OPTIONS[0]).unwrap();
    let offsets: Vec<_> = conversion_registers()
        .map(|reg| (reg, conversion_offset(&original.disassembly, reg)))
        .collect();
    for word in all_words() {
        for options in [OPTIONS[1], OPTIONS[3]] {
            let folded = compile_with(Gfx1030, &literal(word), options).unwrap();
            for &(reg, offset) in &offsets {
                assert!(
                    ir_at(
                        &folded.ir,
                        offset,
                        &format!("const.u32 0x{:08x}", expected(form(reg), word))
                    ),
                    "reg={reg}, word={word:08x}, {options:?}"
                );
            }
        }
    }
    for options in OPTIONS {
        let constant = compile_with(Gfx1030, CONSTANT, options).unwrap();
        let dynamic = compile_with(Gfx1030, DYNAMIC, options).unwrap();
        let masked = compile_with(Gfx1030, MASKED, options).unwrap();
        let half = compile_with(Gfx1030, HALF, options).unwrap();
        let direct = compile_with(Gfx1030, DIRECT, options).unwrap();
        assert_eq!(
            direct.ir.matches("cvt.").count(),
            if options.fold_constants { 0 } else { 7 }
        );
        if options.fold_constants {
            for (index, answer) in DIRECT_ANSWERS.into_iter().enumerate() {
                let offset = conversion_offset(&direct.disassembly, index as u8 + 10);
                assert!(ir_at(
                    &direct.ir,
                    offset,
                    &format!("const.u32 0x{answer:08x}")
                ));
            }
        }
        assert_eq!(masked.ir.matches("merge.lanes").count(), 2);
        assert_eq!(half.ir.matches("cvt.").count(), 2);
        for reg in (30..=35).chain(39..=40) {
            let offset = conversion_offset(&dynamic.disassembly, reg);
            assert_eq!(
                ir_at(&dynamic.ir, offset, "reuse.u32"),
                options.eliminate_common_subexpressions,
                "reg={reg}"
            );
        }
        assert_eq!(
            constant.ir.matches("cvt.").count(),
            if options.fold_constants {
                0
            } else if options.eliminate_common_subexpressions {
                11
            } else {
                19
            }
        );
        eprintln!(
            "{options:?}: MSL bytes {}/{}/{}/{}",
            constant.msl.len(),
            dynamic.msl.len(),
            masked.msl.len(),
            half.msl.len()
        );
    }
}

#[derive(Debug)]
struct Case {
    code: Vec<u8>,
    input: Vec<u32>,
    answer: Vec<u32>,
}
fn cases(native: bool) -> Vec<Case> {
    let mut cases = Vec::new();
    let words = all_words();
    let constant_words: Vec<u32> = if native {
        vec![
            0x0100_0001,
            0x0100_0003,
            0x80ff_7f01,
            0x7fff_ffff,
            u32::MAX,
            SIGN | 1,
            0x3eff_ffff,
            0x3f00_0000,
            0xbf00_0001,
            0x4b00_0001,
            0x4f80_0000,
            0xff80_0000,
            0x7f80_0123,
        ]
    } else {
        SOURCES
            .into_iter()
            .chain([0x7f80_0123, 0xffc0_4321])
            .collect()
    };
    for word in constant_words {
        for reg in conversion_registers() {
            cases.push(Case {
                code: observe(&literal(word), reg),
                input: vec![0],
                answer: vec![expected(form(reg), word)],
            });
        }
    }
    for reg in conversion_registers().chain([2]) {
        let code = observe(DYNAMIC, reg);
        let answer = words
            .iter()
            .map(|&word| {
                if reg == 2 {
                    expected(8, expected(1, word))
                } else {
                    expected(form(reg), word)
                }
            })
            .collect();
        cases.push(Case {
            code,
            input: words.clone(),
            answer,
        });
    }
    for size in [1, 33, 65] {
        for reg in [10, 11] {
            let input = vec![0; size];
            let answer = (0..size)
                .map(|i| {
                    let edge = matches!(i % 32, 0 | 31);
                    if edge == (reg == 10) {
                        0x4b80_0002
                    } else if reg == 10 {
                        0x1234_5678
                    } else {
                        0x8765_4321
                    }
                })
                .collect();
            cases.push(Case {
                code: observe(MASKED, reg),
                input,
                answer,
            });
        }
    }
    for (reg, value) in [(10, 0x3f80_0000), (11, 0x3c00)] {
        cases.push(Case {
            code: observe(HALF, reg),
            input: vec![0; 33],
            answer: vec![value; 33],
        });
    }
    for (index, answer) in DIRECT_ANSWERS.into_iter().enumerate() {
        cases.push(Case {
            code: observe(DIRECT, index as u8 + 10),
            input: vec![0; 33],
            answer: vec![answer; 33],
        });
    }
    cases
}

#[test]
fn conversion_outputs_match_both_cpu_references() {
    let cases = cases(false);
    let words: usize = cases.iter().map(|case| case.input.len()).sum();
    for case in &cases {
        assert_eq!(
            xenora_ref::execute(&case.code, &case.input).unwrap(),
            case.answer
        );
        assert_eq!(
            independent_ref::execute(&case.code, &case.input).unwrap(),
            case.answer
        );
    }
    eprintln!(
        "{} CPU cases, {words} exact words per interpreter",
        cases.len()
    );
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn all_conversion_optimizer_modes_match_native() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let cases = cases(true);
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

#[test]
fn unsupported_conversion_encodings_still_refuse_before_optimization() {
    for code in [
        include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/unsupported-offset.bin")
            .as_slice(),
        include_bytes!(
            "../../../fixtures/rdna2/titan-convert-opt-fixtures/unsupported-unsigned.bin"
        )
        .as_slice(),
        include_bytes!("../../../fixtures/rdna2/titan-convert-opt-fixtures/unsupported-signed.bin")
            .as_slice(),
    ] {
        for options in OPTIONS {
            assert!(
                matches!(compile_with(Gfx1030, code, options), Err(CompileError::Decode(error)) if error.offset == 8)
            );
        }
        assert_eq!(xenora_ref::execute(code, &[0]).unwrap_err().offset, 8);
        assert!(
            independent_ref::execute(code, &[0])
                .unwrap_err()
                .starts_with("0x8:")
        );
    }
}
