// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact VOP3P integer folding and ordered expression-reuse witnesses.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, CompileOptions, ENTRY_POINT, compile_with,
};

const CONSTANT: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-packed-opt-fixtures/constant.bin");
const DYNAMIC: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-packed-opt-fixtures/dynamic.bin");
const MASKED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-packed-opt-fixtures/masked.bin");
const FLOATING: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-packed-opt-fixtures/floating.bin");
const A: u32 = 0x8000_7fff;
const B: u32 = 0xffff_0002;
const C: u32 = 0x0001_fffe;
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

// Independently derived exact words in the fixture's register order.
// The default, mixed-selection, saturation and mixed-lane dot witnesses
// distinguish every integer VOP3P operation and relevant modifier.
const CONSTANT_ANSWERS: [(u8, u32); 53] = [
    (10, 0x8000_fffe),
    (11, 0x7fff_8001),
    (12, 0x8001_7ffd),
    (13, 0xffff_0000),
    (14, 0xffff_0000),
    (15, 0xffff_0000),
    (16, 0xffff_7fff),
    (17, 0x8000_0002),
    (18, 0x8001_fffc),
    (19, 0x8001_fffc),
    (20, 0x7fff_8001),
    (21, 0x8001_7ffd),
    (22, 0xffff_7fff),
    (23, 0x8000_0002),
    (24, 0x0003_7ffc),
    (25, 0x8002_7ffc),
    (26, 0x0002_007c),
    (27, 0x0002_817c),
    (28, 0x0002_0004),
    (29, 0x0002_0094),
    (30, 0x8001_0000),
    (31, 0x7ffe_8002),
    (32, 0x8000_7ffe),
    (33, 0x8000_0002),
    (34, 0x0001_0002),
    (35, 0xffff_0002),
    (36, 0x7fff_0002),
    (37, 0xffff_8000),
    (38, 0x7fff_0001),
    (39, 0x7fff_0001),
    (40, 0x7ffe_8002),
    (41, 0x8000_7ffe),
    (42, 0xffff_8000),
    (43, 0x7fff_0002),
    (44, 0x8000_7fff),
    (45, 0x8001_7ffd),
    (46, 0x7fff_7fff),
    (47, 0xffff_ffff),
    (48, 0xffff_8001),
    (49, 0x0000_7ffd),
    (50, 0x8000_8000),
    (51, 0xffff_ffff),
    (52, 0x7fff_8000),
    (53, 0x8000_7fff),
    (54, 0x8000_ffff),
    (55, 0x0001_ffff),
    (56, 0xffff_ffff),
    (60, 0xbf80_fefd),
    (61, 0x4180_fefd),
    (62, 0xffff_bf7d),
    (63, 0x0001_3f7d),
    (64, 0xffff_ffc6),
    (65, 0x0000_0206),
];

#[derive(Clone, Copy)]
struct Spec {
    form: usize,
    low: usize,
    high: usize,
    clamp: bool,
}

impl Spec {
    const fn default(form: usize) -> Self {
        Self {
            form,
            low: 0,
            high: 7,
            clamp: false,
        }
    }
    const fn mixed(form: usize) -> Self {
        Self {
            form,
            low: 5,
            high: 2,
            clamp: false,
        }
    }
}

// Guide 12.10 and 13.3.6: independent exact mathematical oracle. Treat each
// selected half as its own integer, apply the arithmetic before reduction,
// and use a radix expansion for dot products. No ISA/compiler enums or
// production evaluator are used to derive these expected dwords.
fn expected(spec: Spec, words: [u32; 3]) -> u32 {
    if spec.form >= 14 {
        let bits = match spec.form {
            14 | 15 => 16,
            16 | 17 => 8,
            18 | 19 => 4,
            _ => unreachable!(),
        };
        let radix = 1i128 << bits;
        let digit = |word: u32, index: u32| {
            let raw = (i128::from(word) / radix.pow(index)) % radix;
            if spec.form.is_multiple_of(2) && raw >= radix / 2 {
                raw - radix
            } else {
                raw
            }
        };
        let total = (0..32 / bits).fold(i128::from(words[2]), |sum, i| {
            sum + digit(words[0], i) * digit(words[1], i)
        });
        return total.rem_euclid(1i128 << 32) as u32;
    }
    let halves = |selection: usize| {
        let pick = |index: usize| {
            let word = i128::from(words[index]);
            if selection & (1 << index) == 0 {
                word % 65536
            } else {
                word / 65536
            }
        };
        let (a, b, c) = (pick(0), pick(1), pick(2));
        let signed = |x: i128| if x >= 32768 { x - 65536 } else { x };
        let (sa, sb, sc) = (signed(a), signed(b), signed(c));
        let result = match spec.form {
            0 => a * b,
            1 => sa + sb,
            2 => sa - sb,
            3 => b * (1i128 << (a % 16)),
            4 => b / (1i128 << (a % 16)),
            5 => sb.div_euclid(1i128 << (a % 16)),
            6 => sa.max(sb),
            7 => sa.min(sb),
            8 => sa * sb + sc,
            9 => a * b + c,
            10 => a + b,
            11 => a - b,
            12 => a.max(b),
            13 => a.min(b),
            _ => unreachable!(),
        };
        let bounded = if spec.clamp {
            if matches!(spec.form, 1 | 2 | 8) {
                result.clamp(-32768, 32767)
            } else {
                result.clamp(0, 65535)
            }
        } else {
            result
        };
        bounded.rem_euclid(65536) as u32
    };
    halves(spec.low) | (halves(spec.high) << 16)
}

fn dynamic_answer(reg: u8, x: u32) -> u32 {
    let words = [x, B, C];
    match reg {
        10..=29 => expected(Spec::default(usize::from(reg - 10)), words),
        40..=59 => expected(Spec::default(usize::from(reg - 40)), words),
        70 => expected(Spec::default(1), words),
        71 | 77 => expected(
            Spec {
                low: 1,
                ..Spec::default(1)
            },
            words,
        ),
        72 => expected(
            Spec {
                high: 2,
                ..Spec::default(1)
            },
            words,
        ),
        73 => expected(
            Spec {
                clamp: true,
                ..Spec::default(1)
            },
            words,
        ),
        74 => expected(Spec::default(2), [B, x, C]),
        75 => expected(Spec::default(8), [x, B, B]),
        76 => expected(Spec::default(14), [x, B, B]),
        78 => expected(
            Spec {
                clamp: true,
                ..Spec::mixed(1)
            },
            words,
        ),
        _ => unreachable!(),
    }
}

fn masked_answer(reg: u8, index: usize, x: u32) -> u32 {
    let edge = matches!(index % 32, 0 | 31);
    let (active, old) = if reg == 10 {
        (edge, 0x1234_5678)
    } else {
        (!edge, 0x8765_4321)
    };
    if active {
        expected(Spec::default(1), [x, B, C])
    } else {
        old
    }
}

fn inputs() -> Vec<Vec<u32>> {
    let values = [
        0,
        A,
        B,
        C,
        u32::MAX,
        0x8000_8000,
        0x7fff_0001,
        0x80ff_7f01,
        0x8888_8888,
        0x001f_0010,
    ];
    [1usize, 33, 97]
        .into_iter()
        .map(|size| values.into_iter().cycle().take(size).collect())
        .collect()
}

fn observe(code: &[u8], reg: u8) -> Vec<u8> {
    let offset = code.len() - 16;
    assert_eq!(
        &code[offset..offset + 8],
        &[0, 0x20, 0x70, 0xe0, 0, 10, 1, 0x80]
    );
    let mut program = code.to_vec();
    program[offset + 5] = reg;
    program
}

const FLOAT_ANSWERS: [u32; 5] = [
    0x4200_4200,
    0x4000_4000,
    0x3c00_3c00,
    0x4000_4000,
    0x4200_4200,
];

#[derive(Clone, Copy, Debug)]
enum Family {
    Constant,
    Dynamic,
    Masked,
    Floating,
}

fn observations() -> Vec<(Family, &'static [u8], u8)> {
    let mut result = Vec::new();
    result.extend(
        CONSTANT_ANSWERS
            .iter()
            .map(|&(reg, _)| (Family::Constant, CONSTANT, reg)),
    );
    result.extend(
        (10..=29)
            .chain(40..=59)
            .chain(70..=78)
            .map(|reg| (Family::Dynamic, DYNAMIC, reg)),
    );
    result.extend(
        [10, 11]
            .into_iter()
            .map(|reg| (Family::Masked, MASKED, reg)),
    );
    result.extend(
        (10..=14)
            .chain(20..=24)
            .map(|reg| (Family::Floating, FLOATING, reg)),
    );
    result
}

fn answers(family: Family, reg: u8, input: &[u32]) -> Vec<u32> {
    input
        .iter()
        .enumerate()
        .map(|(index, &x)| match family {
            Family::Constant => CONSTANT_ANSWERS.iter().find(|&&(r, _)| r == reg).unwrap().1,
            Family::Dynamic => dynamic_answer(reg, x),
            Family::Masked => masked_answer(reg, index, x),
            Family::Floating => FLOAT_ANSWERS[usize::from(reg % 10)],
        })
        .collect()
}

fn packed_offset(disassembly: &str, reg: u8) -> usize {
    let dst = format!(" v{reg},");
    let line = disassembly
        .lines()
        .find(|line| (line.contains(": v_pk_") || line.contains(": v_dot")) && line.contains(&dst))
        .unwrap();
    usize::from_str_radix(line.split_once(':').unwrap().0, 16).unwrap()
}

fn ir_at(ir: &str, offset: usize, token: &str) -> bool {
    ir.lines()
        .any(|line| line.starts_with(&format!("{offset:04x}:")) && line.contains(token))
}

#[test]
fn exact_folded_dwords_and_ordered_cse_keys() {
    for (index, options) in OPTIONS.into_iter().enumerate() {
        let constant = compile_with(Gfx1030, CONSTANT, options).unwrap();
        if options.fold_constants {
            assert_eq!(constant.ir.matches("packed.").count(), 0);
            for &(reg, answer) in &CONSTANT_ANSWERS {
                let offset = packed_offset(&constant.disassembly, reg);
                assert!(
                    ir_at(&constant.ir, offset, &format!("const.u32 0x{answer:08x}")),
                    "v{reg}, {options:?}"
                );
            }
        }
        let dynamic = compile_with(Gfx1030, DYNAMIC, options).unwrap();
        assert_eq!(
            dynamic.ir.matches("packed.").count(),
            [49, 49, 27, 27][index],
            "{options:?}"
        );
        for reg in (40..=59).chain([70, 77]) {
            let offset = packed_offset(&dynamic.disassembly, reg);
            assert_eq!(
                ir_at(&dynamic.ir, offset, "reuse.u32"),
                options.eliminate_common_subexpressions,
                "v{reg}"
            );
        }
        for reg in [71, 72, 73, 74, 75, 76, 78] {
            assert!(
                ir_at(
                    &dynamic.ir,
                    packed_offset(&dynamic.disassembly, reg),
                    "packed."
                ),
                "v{reg}"
            );
        }
        let masked = compile_with(Gfx1030, MASKED, options).unwrap();
        assert_eq!(masked.ir.matches("packed.").count(), [2, 2, 1, 1][index]);
        assert_eq!(masked.ir.matches("merge.lanes").count(), 2);
        let floating = compile_with(Gfx1030, FLOATING, options).unwrap();
        assert_eq!(floating.ir.matches("packed.").count(), 10);
        eprintln!(
            "{options:?}: constant/dynamic/masked/floating MSL bytes {}/{}/{}/{}",
            constant.msl.len(),
            dynamic.msl.len(),
            masked.msl.len(),
            floating.msl.len()
        );
    }
}

#[test]
fn independent_oracle_agrees_with_literal_anchors() {
    for (form, &(_, answer)) in CONSTANT_ANSWERS[..20].iter().enumerate() {
        assert_eq!(expected(Spec::default(form), [A, B, C]), answer);
    }
    for (form, &(_, answer)) in CONSTANT_ANSWERS[20..34].iter().enumerate() {
        assert_eq!(expected(Spec::mixed(form), [A, B, C]), answer);
    }
    for (index, form) in [1, 2, 8, 9, 10, 11].into_iter().enumerate() {
        assert_eq!(
            expected(
                Spec {
                    clamp: true,
                    ..Spec::default(form)
                },
                [A, B, C]
            ),
            CONSTANT_ANSWERS[34 + index].1
        );
    }
}

#[test]
fn all_observations_match_both_cpu_references() {
    for (family, code, reg) in observations() {
        let code = observe(code, reg);
        for input in inputs() {
            let answer = answers(family, reg, &input);
            assert_eq!(
                xenora_ref::execute(&code, &input).unwrap(),
                answer,
                "{family:?} v{reg}"
            );
            assert_eq!(
                independent_ref::execute(&code, &input).unwrap(),
                answer,
                "{family:?} v{reg}"
            );
        }
    }
}

#[test]
fn all_options_preserve_packed_decoder_and_partial_exec_refusals() {
    let original = compile_with(Gfx1030, CONSTANT, OPTIONS[0]).unwrap();
    let multiply = packed_offset(&original.disassembly, 10);
    let dot = packed_offset(&original.disassembly, 24);
    let masked = compile_with(Gfx1030, MASKED, OPTIONS[0]).unwrap();
    let partial = packed_offset(&masked.disassembly, 10);
    for options in OPTIONS {
        // Unsupported integer clamp, negate fields, and a nondefault dot selector.
        for (offset, bit) in [
            (multiply, 15),
            (multiply, 8),
            (multiply, 61),
            (dot, 11),
            (dot, 15),
        ] {
            let mut invalid = CONSTANT.to_vec();
            invalid[offset + bit / 8] ^= 1u8 << (bit % 8);
            assert!(matches!(
                compile_with(Gfx1030,&invalid,options),
                Err(CompileError::Decode(error)) if error.offset==offset
            ));
        }
        let mut invalid = MASKED.to_vec();
        invalid[partial] = 99;
        assert!(matches!(
            compile_with(Gfx1030,&invalid,options),
            Err(CompileError::Verify{offset,reason:"partial EXEC requires an initialized vector destination"}) if offset==partial
        ));
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn every_packed_optimizer_mode_matches_native_exact_words() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let mut launches = 0;
    let mut words = 0;
    for (family, code, reg) in observations() {
        let code = observe(code, reg);
        for options in OPTIONS {
            let shader = compile_with(Gfx1030, &code, options).unwrap();
            for input in inputs() {
                let answer = answers(family, reg, &input);
                let actual = gpu.run_words(&shader.msl, ENTRY_POINT, &input).unwrap();
                assert_eq!(actual, answer, "{family:?} v{reg} {options:?}");
                launches += 1;
                words += input.len();
            }
        }
    }
    eprintln!(
        "{launches} dispatches, {words} exact words on {}",
        gpu.device_name()
    );
}
