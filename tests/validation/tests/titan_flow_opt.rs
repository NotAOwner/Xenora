// SPDX-License-Identifier: GPL-3.0-or-later

//! Original Wave32 bounded-loop and runtime-mask optimizer regression.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, CompileOptions, ComputeOutputMemory, ENTRY_POINT,
    compile_with,
};

const LOOP: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-flow-opt-fixtures/titan-flow-opt-loop.bin");
const MASK_MEMORY: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-flow-opt-fixtures/titan-flow-opt-mask-memory.bin"
);
const UNBOUNDED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-flow-opt-fixtures/titan-flow-opt-unbounded.bin");
const TRIPS: [u16; 4] = [0, 1, 3, 5];
const TRIP_WORD: usize = 0x38;
const INITIAL: u32 = 0xffff_fff0;
const OPTIONS: [(&str, CompileOptions); 4] = [
    (
        "default",
        CompileOptions {
            fold_constants: false,
            eliminate_common_subexpressions: false,
        },
    ),
    (
        "fold",
        CompileOptions {
            fold_constants: true,
            eliminate_common_subexpressions: false,
        },
    ),
    (
        "cse",
        CompileOptions {
            fold_constants: false,
            eliminate_common_subexpressions: true,
        },
    ),
    (
        "both",
        CompileOptions {
            fold_constants: true,
            eliminate_common_subexpressions: true,
        },
    ),
];

fn program(trips: u16) -> Vec<u8> {
    let mut code = LOOP.to_vec();
    assert_eq!(
        &code[TRIP_WORD..TRIP_WORD + 4],
        &0xb014_0003u32.to_le_bytes()
    );
    code[TRIP_WORD..TRIP_WORD + 2].copy_from_slice(&trips.to_le_bytes());
    code
}

fn patterns() -> Vec<(&'static str, Vec<u32>)> {
    let values = [1, 2, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0, u32::MAX];
    let mut lane31 = vec![0; 33];
    lane31[31] = 1;
    let mut tail = vec![0; 33];
    tail[32] = 1;
    let mut separated = vec![0; 97];
    separated[32..64].copy_from_slice(&values.into_iter().cycle().take(32).collect::<Vec<_>>());
    separated[96] = u32::MAX;
    vec![
        ("single zero", vec![0]),
        ("single active", vec![u32::MAX]),
        ("all zero", vec![0; 65]),
        ("all active", values.into_iter().cycle().take(65).collect()),
        (
            "mixed partial wave",
            (0..97)
                .map(|i| {
                    if i % 2 == 0 {
                        0
                    } else {
                        values[i % values.len()]
                    }
                })
                .collect(),
        ),
        ("last lane only", lane31),
        ("partial tail only", tail),
        ("empty and active waves", separated),
    ]
}

// AMD 70648: scalar control ignores EXEC; vector writes preserve inactive
// lanes; VCC is a wave-local unsigned compare result; both mask-testing
// branches test only that wave. ADD_NC computes modulo 2^32. Derive the
// final word without running the lifted program or its reference model.
fn expected(input: &[u32], trips: u16) -> Vec<u32> {
    input
        .chunks(32)
        .flat_map(|wave| {
            let any = wave.iter().any(|&x| x != 0);
            wave.iter().map(move |&x| {
                if x == 0 {
                    if any { INITIAL } else { INITIAL ^ 5 }
                } else {
                    let q = x ^ 5;
                    INITIAL
                        .wrapping_add(10 * u32::from(trips) + 5)
                        .wrapping_add(q)
                        ^ q
                }
            })
        })
        .collect()
}

#[test]
fn literal_and_wave_boundary_known_answers() {
    let input = [1, 2, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_fff0, u32::MAX];
    let anchors = [
        [
            0xffff_fffd,
            0xffff_fffb,
            0xffff_fff5,
            0x0000_0015,
            0xffff_ffff,
            0x0000_001f,
            0x0000_0015,
        ],
        [7, 1, 0xffff_ffff, 3, 1, 1, 3],
        [
            0x13,
            0x1d,
            0x13,
            0xffff_fff7,
            0x1d,
            0xffff_fffd,
            0xffff_fff7,
        ],
        [
            0x2f,
            0x29,
            0x27,
            0xffff_ffdb,
            0x29,
            0xffff_ffe9,
            0xffff_ffdb,
        ],
    ];
    for (trips, words) in TRIPS.into_iter().zip(anchors) {
        assert_eq!(expected(&input, trips), words);
        let mut mixed = vec![0; 33];
        mixed[31] = 1;
        let result = expected(&mixed, trips);
        assert_eq!(result[..31], [INITIAL; 31]);
        assert_eq!(result[31], words[0]);
        assert_eq!(result[32], INITIAL ^ 5);
        mixed[31] = 0;
        mixed[32] = 1;
        let result = expected(&mixed, trips);
        assert_eq!(result[..32], [INITIAL ^ 5; 32]);
        assert_eq!(result[32], words[0]);
    }
}

#[test]
fn cpu_references_and_every_optimization_mode_accept_bounded_programs() {
    for trips in TRIPS {
        let code = program(trips);
        for (name, options) in OPTIONS {
            let shader = compile_with(Gfx1030, &code, options)
                .unwrap_or_else(|error| panic!("{trips} trips {name}: {error}"));
            assert_eq!(shader.compute_output, Some(ComputeOutputMemory::LaneLocal));
            // The first two adds and the repeated XOR belong to exact byte
            // offsets in the original; verify that each requested pass really
            // rewrote the pure operations, while the runtime joins survive.
            let add = if options.fold_constants {
                "const.u32 0x00000005"
            } else {
                "add.u32"
            };
            let duplicate_add = if options.fold_constants {
                "const.u32 0x00000005"
            } else if options.eliminate_common_subexpressions {
                "reuse.u32"
            } else {
                "add.u32"
            };
            let duplicate_xor = if options.eliminate_common_subexpressions {
                "reuse.u32"
            } else {
                "xor.b32"
            };
            for (offset, instruction) in [
                ("0020:", add),
                ("0024:", duplicate_add),
                ("002c:", duplicate_xor),
            ] {
                assert!(
                    shader
                        .ir
                        .lines()
                        .any(|line| line.starts_with(offset) && line.contains(instruction)),
                    "{trips} {name} missing {offset} {instruction}: {}",
                    shader.ir
                );
            }
            assert!(
                shader.ir.contains("merge.runtime")
                    && shader.ir.contains("branch.execz")
                    && shader.ir.contains("branch.vccz"),
                "{trips} {name}: {}",
                shader.ir
            );
            eprintln!(
                "TITAN flow: trips={trips}, mode={name}, IR={} bytes, MSL={} bytes",
                shader.ir.len(),
                shader.msl.len()
            );
        }
        for (name, input) in patterns() {
            let words = expected(&input, trips);
            assert_eq!(
                xenora_ref::execute(&code, &input).unwrap(),
                words,
                "{trips} {name}"
            );
            assert_eq!(
                independent_ref::execute(&code, &input).unwrap(),
                words,
                "{trips} {name}"
            );
        }
    }
}

#[test]
fn rejects_runtime_memory_and_backward_mask_branch_for_all_modes() {
    for (code, name, offset, compiler_reason, reference_reason, independent_reason) in [
        (
            MASK_MEMORY,
            "runtime mask memory",
            0x18,
            "vector or data-share memory requires full Wave32 EXEC",
            "memory and waits require a compile-time EXEC mask",
            "memory and waits require a compile-time EXEC mask",
        ),
        (
            UNBOUNDED,
            "backward mask branch",
            0x1c,
            "runtime loop termination is not provable in the structured subset",
            "runtime loop termination is not provable in the structured subset",
            "runtime loop termination is not provable in the structured subset",
        ),
    ] {
        for (mode, opts) in OPTIONS {
            let error = compile_with(Gfx1030, code, opts).expect_err(name);
            assert!(
                matches!(error, CompileError::Verify { offset: actual, reason } if actual==offset && reason==compiler_reason),
                "{name} {mode}: {error}"
            );
        }
        for input in [[1, 0], [0, 1]] {
            let error = xenora_ref::execute(code, &input).expect_err(name);
            assert_eq!(error.offset, offset, "{name}");
            assert_eq!(error.detail, reference_reason, "{name}");
            let error = independent_ref::execute(code, &input).expect_err(name);
            assert_eq!(
                error,
                format!("{offset:#x}: {independent_reason}"),
                "{name}"
            );
        }
    }
}

#[test]
fn refuses_branch_into_the_second_word_of_a_vop3_instruction() {
    let mut code = program(3);
    const BRANCH: usize = 0x5c;
    assert_eq!(&code[BRANCH..BRANCH + 4], &0xbf88_0002u32.to_le_bytes());
    code[BRANCH] = 1; // target 0x64, the second word of the add at 0x60.
    for (mode, options) in OPTIONS {
        let error = compile_with(Gfx1030, &code, options).unwrap_err();
        assert!(
            matches!(error, CompileError::Decode(decode) if decode.offset == BRANCH),
            "{mode}: {error}"
        );
        assert!(
            error
                .to_string()
                .contains("branch target 0x64 is outside instruction boundaries"),
            "{mode}: {error}"
        );
    }
    let input = [0, 1];
    let error = xenora_ref::execute(&code, &input).unwrap_err();
    assert_eq!(error.offset, BRANCH);
    assert_eq!(error.detail, "branch target is not an instruction boundary");
    let error = independent_ref::execute(&code, &input).unwrap_err();
    assert_eq!(error, "0x5c: branch target 0x64 is not a boundary");
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn all_optimizer_modes_match_native_wave_masks_and_words() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().unwrap();
    let mut launches = 0;
    let mut words = 0;
    for trips in TRIPS {
        let code = program(trips);
        for (mode, options) in OPTIONS {
            let shader = compile_with(Gfx1030, &code, options).unwrap();
            for (name, input) in patterns() {
                let known = expected(&input, trips);
                for width in [32, 64, 96] {
                    let actual = gpu
                        .run_words_with_group_width(&shader.msl, ENTRY_POINT, &input, width)
                        .unwrap()
                        .output;
                    assert_eq!(
                        actual, known,
                        "{trips} trips, {mode}, {name}, width {width}"
                    );
                    launches += 1;
                    words += input.len();
                }
            }
        }
    }
    eprintln!(
        "TITAN flow: {launches} native launches and {words} word comparisons on {}",
        gpu.device_name()
    );
}
