// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact per-lane and wave-uniform SSA selection regression witnesses.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, CompileOptions, ENTRY_POINT, compile_with,
};

const STATIC: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-mask-simplification-fixtures/static.bin");
const RUNTIME: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-mask-simplification-fixtures/runtime.bin");
const UNIFORM: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-mask-simplification-fixtures/uniform.bin");
const POLARITY: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-mask-simplification-fixtures/polarity.bin");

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
const VARYING_REGS: &[u8] = &[4, 6, 7, 8, 9, 11, 12, 14, 15];
const UNIFORM_REGS: &[u8] = &[4, 6, 7, 8, 9, 10, 11, 12, 14, 15];
const POLARITY_REGS: &[u8] = &[8, 9, 10];

#[derive(Clone, Copy, Debug)]
enum Kind {
    Static,
    Runtime,
    Uniform,
    Polarity,
}
const WITNESSES: [(Kind, &[u8], &[u8]); 4] = [
    (Kind::Static, STATIC, VARYING_REGS),
    (Kind::Runtime, RUNTIME, VARYING_REGS),
    (Kind::Uniform, UNIFORM, UNIFORM_REGS),
    (Kind::Polarity, POLARITY, POLARITY_REGS),
];

fn output_register(code: &[u8], reg: u8) -> Vec<u8> {
    let offset = code.len() - 16;
    assert_eq!(
        &code[offset..offset + 8],
        &[0, 0x20, 0x70, 0xe0, 0, 4, 1, 0x80]
    );
    let mut code = code.to_vec();
    code[offset + 5] = reg;
    code
}

fn inputs() -> Vec<Vec<u32>> {
    let mut last = vec![0; 33];
    last[31] = 1;
    let mut tail = vec![0; 33];
    tail[32] = 0x8000_0000;
    vec![
        vec![0],
        vec![0x89ab_cdef],
        vec![0; 65],
        vec![u32::MAX; 65],
        vec![0; 31],
        vec![1; 32],
        last,
        tail,
        [0, 1, 0x8000_0000, 0x1234_5678, u32::MAX, 0, 0]
            .into_iter()
            .cycle()
            .take(97)
            .collect(),
    ]
}

// RDNA 2 guide 3.9, 12.3 and 12.5: a lane write is gated by its
// EXEC bit; branches instead test the whole mask of the present wave.
// Compute the four fixture families directly from the original operands.
fn expected(kind: Kind, reg: u8, input: &[u32]) -> Vec<u32> {
    input
        .chunks(32)
        .flat_map(|wave| {
            let any_nonzero = wave.iter().any(|&word| word != 0);
            let any_zero = wave.contains(&0);
            wave.iter().enumerate().map(move |(lane, &word)| {
                let a = word ^ 0x1357_9bdf;
                let b = word ^ 0x2468_ace0;
                let selected = match kind {
                    Kind::Static => lane == 0 || lane == 31,
                    Kind::Runtime | Kind::Polarity => word != 0,
                    Kind::Uniform => any_nonzero,
                };
                let second = match kind {
                    Kind::Uniform => any_zero,
                    _ => !selected,
                };
                if matches!(kind, Kind::Polarity) {
                    return if reg == 9 || !selected { a } else { b };
                }
                match reg {
                    4 => a,
                    6 => 0x7fc0_0001,
                    7 => {
                        if selected {
                            0x7fc0_0002
                        } else {
                            0x7fc0_0001
                        }
                    }
                    8..=10 => {
                        if selected {
                            b
                        } else {
                            a
                        }
                    }
                    11 => {
                        if selected {
                            a
                        } else {
                            b
                        }
                    }
                    12 => {
                        if second {
                            b
                        } else {
                            a
                        }
                    }
                    14 => {
                        if selected {
                            0x8000_0000
                        } else {
                            0
                        }
                    }
                    15 => word,
                    _ => unreachable!("unknown observation register"),
                }
            })
        })
        .collect()
}

fn ir_at(ir: &str, offset: usize, token: &str) -> bool {
    ir.lines()
        .any(|line| line.starts_with(&format!("{offset:04x}:")) && line.contains(token))
}

#[test]
fn selection_passes_remove_only_equal_or_identically_keyed_choices() {
    for (name, code, token) in [
        ("static", STATIC, "merge.lanes"),
        ("runtime", RUNTIME, "merge.runtime"),
        ("uniform", UNIFORM, "join.vccz"),
    ] {
        for (index, options) in OPTIONS.into_iter().enumerate() {
            let compiled = compile_with(Gfx1030, code, options).unwrap();
            let count = compiled.ir.matches(token).count();
            assert_eq!(
                count,
                [9, 8, 5, 5][index],
                "{name} {options:?}\n{}",
                compiled.ir
            );
            // Distinct NaN payloads, signed zeros, ordered choices and
            // predicates survive at the original merge or branch target.
            if name == "uniform" {
                for offset in [0x88, 0x9c] {
                    assert!(ir_at(&compiled.ir, offset, token));
                }
                assert_eq!(
                    ir_at(&compiled.ir, 0x90, "reuse.u32"),
                    options.eliminate_common_subexpressions
                );
                assert_eq!(
                    ir_at(&compiled.ir, 0x90, token),
                    !options.eliminate_common_subexpressions
                );
            } else {
                let different_mask = if name == "static" { 0x90 } else { 0x94 };
                for offset in [0x68, 0x70, 0x78, 0x7c, different_mask] {
                    assert!(ir_at(&compiled.ir, offset, token));
                }
                assert_eq!(
                    ir_at(&compiled.ir, 0x60, token),
                    !options.fold_constants && !options.eliminate_common_subexpressions
                );
                for offset in [0x5c, 0x74, 0x84] {
                    assert_eq!(
                        ir_at(&compiled.ir, offset, "reuse.u32"),
                        options.eliminate_common_subexpressions
                    );
                    assert_eq!(
                        ir_at(&compiled.ir, offset, token),
                        !options.eliminate_common_subexpressions
                    );
                }
            }
            eprintln!(
                "{name} {options:?}: {count} selections, {} MSL bytes",
                compiled.msl.len()
            );
        }
    }
    for (index, options) in OPTIONS.into_iter().enumerate() {
        let compiled = compile_with(Gfx1030, POLARITY, options).unwrap();
        assert_eq!(
            compiled.ir.matches("merge.runtime").count(),
            [3, 3, 1, 1][index]
        );
        assert_eq!(
            compiled.ir.matches("join.execz").count(),
            [2, 2, 1, 1][index]
        );
        assert_eq!(compiled.ir.matches("join.execnz").count(), 1);
        assert!(ir_at(&compiled.ir, 0x64, "join.execz"));
        assert!(ir_at(&compiled.ir, 0x6c, "join.execnz"));
        assert_eq!(
            ir_at(&compiled.ir, 0x74, "join.execz"),
            !options.eliminate_common_subexpressions
        );
        assert_eq!(
            ir_at(&compiled.ir, 0x74, "reuse.u32"),
            options.eliminate_common_subexpressions
        );
        // Branch annotations and mask construction stay in the IR.
        assert_eq!(compiled.ir.matches("branch.execz").count(), 2);
        assert_eq!(compiled.ir.matches("branch.execnz").count(), 1);
        eprintln!("polarity {options:?}: {} MSL bytes", compiled.msl.len());
    }
}

#[test]
fn all_observations_match_both_cpu_references() {
    for (kind, code, registers) in WITNESSES {
        for &reg in registers {
            let code = output_register(code, reg);
            for input in inputs() {
                let answer = expected(kind, reg, &input);
                assert_eq!(
                    xenora_ref::execute(&code, &input).unwrap(),
                    answer,
                    "{kind:?} v{reg}"
                );
                assert_eq!(
                    independent_ref::execute(&code, &input).unwrap(),
                    answer,
                    "{kind:?} v{reg}"
                );
            }
        }
    }
}

#[test]
fn all_options_preserve_uninitialized_and_mutable_replay_refusals() {
    let mut uninitialized = STATIC.to_vec();
    // First masked XOR, v4 <- v1 xor v2. Change VDST to v99.
    assert_eq!(&STATIC[0x5c..0x60], &0x3a08_0501u32.to_le_bytes());
    let word = (0x3a08_0501u32 & !(0xff << 17)) | (99 << 17);
    uninitialized[0x5c..0x60].copy_from_slice(&word.to_le_bytes());

    let atomic = include_bytes!("../../../fixtures/rdna2/mubuf-atomic.bin");
    let mut mutable = atomic[..68].to_vec();
    // Under partial EXEC, move the returned old atomic word to itself.
    // A redundant merge may disappear but the mutable replay must still fail.
    for word in [
        0xbefe03ffu32,
        0x80000001,
        0x7e0c0306,
        0xbefe03c1,
        0x7d840f06,
    ] {
        mutable.extend(word.to_le_bytes());
    }
    mutable.extend(&atomic[68..]);
    for options in OPTIONS {
        assert!(matches!(
            compile_with(Gfx1030, &uninitialized, options),
            Err(CompileError::Verify {
                offset: 0x5c,
                reason: "partial EXEC requires an initialized vector destination"
            })
        ));
        assert!(matches!(
            compile_with(Gfx1030, &mutable, options),
            Err(CompileError::Verify {
                offset: 0x54,
                reason: "wave-mask recomputation cannot replay a mutable memory operation",
            })
        ));
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn all_optimized_selections_match_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let mut dispatches = 0;
    let mut words = 0;
    for (kind, code, registers) in WITNESSES {
        for &reg in registers {
            let code = output_register(code, reg);
            for options in OPTIONS {
                let shader = compile_with(Gfx1030, &code, options).unwrap();
                for input in inputs() {
                    let answer = expected(kind, reg, &input);
                    let output = gpu.run_words(&shader.msl, ENTRY_POINT, &input).unwrap();
                    assert_eq!(output, answer, "{kind:?} v{reg} {options:?}");
                    dispatches += 1;
                    words += input.len();
                }
            }
        }
    }
    eprintln!(
        "{dispatches} dispatches, {words} exact words on {}",
        gpu.device_name()
    );
}
