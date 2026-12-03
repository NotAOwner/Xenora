// SPDX-License-Identifier: GPL-3.0-or-later

//! Cross-stage binary16 witnesses using literal, independently derived words.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileError, ComputeOutputMemory, ENTRY_POINT, PIXEL_ENTRY_POINT,
    VERTEX_ENTRY_POINT, compile, compile_graphics,
};

const ADD: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-add-vs.bin"
);
const MUL: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-mul-vs.bin"
);
const MIN: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-min-vs.bin"
);
const MAX: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-max-vs.bin"
);
const FMA: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-fma-vs.bin"
);
const ADD_SELECT_NEG: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-add-select-neg-vs.bin"
);
const ADD_SELECT_CLAMP: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-add-select-clamp-vs.bin"
);
const MUL_CLAMP: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-mul-clamp-vs.bin"
);
const FMA_SELECT_NEG: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-fma-select-neg-vs.bin"
);
const ADD_ALIAS_SRC1: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-add-alias-src1-vs.bin"
);
const FMA_ALIAS_SRC2: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-fma-alias-src2-vs.bin"
);
const FMA_HI_SELECT: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-fma-hi-select-vs.bin"
);
const CS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-cs-shell.bin"
);
const PS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-packed-edges-fixtures/titan-packed-edges-ps-shell.bin"
);
const CONSTANT_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-constant-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const CS_OP: usize = 28;
const OP_AND_MOVE: usize = 12;
const PS_OP: usize = 32;
const LANES: usize = 35;
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];
const CLEAR: [u8; 4] = [19, 43, 93, 251];
const MATCH: [u8; 4] = [0, 255, 0, 255];
const MISMATCH: [u8; 4] = [255, 255, 0, 255];

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    vertex: &'static [u8],
    sources: [u32; 3],
    expected: u32,
}

impl Case {
    const fn new(
        name: &'static str,
        vertex: &'static [u8],
        sources: [u32; 3],
        expected: u32,
    ) -> Self {
        Self {
            name,
            vertex,
            sources,
            expected,
        }
    }
}

// AMD 70648 §§6.4, 6.5, 6.7, 12.10 and 13.3.6; fixed RN-even and
// denormal-preserving mode. High and low halves have distinct literal answers.
const ORDINARY: [u32; 3] = [0xc000_3c00, 0x3800_4200, 0x4000_bc00];
const CASES: &[Case] = &[
    Case::new("add ordinary", ADD, ORDINARY, 0xbe00_4400),
    Case::new("mul ordinary", MUL, ORDINARY, 0xbc00_4200),
    Case::new("min ordinary", MIN, ORDINARY, 0xc000_3c00),
    Case::new("max ordinary", MAX, ORDINARY, 0x3800_4200),
    Case::new("fma ordinary", FMA, ORDINARY, 0x3c00_4000),
    // Both exact ties straddle 1.0; one rounds down, one up to an even bit.
    Case::new("add ties", ADD, [0x3c01_3c00, 0x1000_1000, 0], 0x3c02_3c00),
    Case::new(
        "add ties mirrored",
        ADD,
        [0x3c00_3c01, 0x1000_1000, 0],
        0x3c00_3c02,
    ),
    Case::new(
        "add normal boundary",
        ADD,
        [0x0400_03ff, 0x8001_0001, 0],
        0x03ff_0400,
    ),
    Case::new(
        "add signed zeros",
        ADD,
        [0x8000_8000, 0x8000_0000, 0],
        0x8000_0000,
    ),
    Case::new(
        "add finite overflow",
        ADD,
        [0xfc00_7bff, 0xbc00_7bff, 0],
        0xfc00_7c00,
    ),
    Case::new(
        "add subnormals",
        ADD,
        [0x8001_0001, 0x8001_0001, 0],
        0x8002_0002,
    ),
    // Half of the minimum subnormal ties to zero; half of three rounds to two.
    Case::new(
        "mul subnormal ties",
        MUL,
        [0x0003_0001, 0x3800_3800, 0],
        0x0002_0000,
    ),
    Case::new(
        "mul normal boundary",
        MUL,
        [0x03ff_0400, 0x4000_3800, 0],
        0x07fe_0200,
    ),
    Case::new(
        "mul overflow and zero",
        MUL,
        [0x7bff_8000, 0x4000_c000, 0],
        0x7c00_0000,
    ),
    Case::new(
        "mul infinity signs",
        MUL,
        [0xfc00_7c00, 0xbc00_c000, 0],
        0x7c00_fc00,
    ),
    Case::new(
        "mul signed denormals",
        MUL,
        [0x8400_0400, 0x3800_3800, 0],
        0x8200_0200,
    ),
    Case::new(
        "min signed zero",
        MIN,
        [0x0000_8000, 0x8000_0000, 0],
        0x8000_8000,
    ),
    Case::new(
        "max signed zero",
        MAX,
        [0x0000_8000, 0x8000_0000, 0],
        0x0000_0000,
    ),
    Case::new(
        "min infinity",
        MIN,
        [0xfc00_7c00, 0xbc00_3c00, 0],
        0xfc00_3c00,
    ),
    Case::new(
        "max infinity",
        MAX,
        [0xfc00_7c00, 0xbc00_3c00, 0],
        0xbc00_7c00,
    ),
    Case::new(
        "min subnormals",
        MIN,
        [0x0400_8001, 0x03ff_0001, 0],
        0x03ff_8001,
    ),
    Case::new(
        "max subnormals",
        MAX,
        [0x0400_8001, 0x03ff_0001, 0],
        0x0400_0001,
    ),
    // (1+2^-10)(1-2^-10)-1 = -2^-20 exactly. Separate multiplication
    // rounding would cancel to zero; the other half produces +2^-20.
    Case::new(
        "fma fused opposite signs",
        FMA,
        [0xbc01_3c01, 0x3bfe_3bfe, 0x3c00_bc00],
        0x0010_8010,
    ),
    Case::new(
        "fma fused with normal high",
        FMA,
        [0x4000_3c01, 0x4200_3bfe, 0xc500_bc00],
        0x3c00_8010,
    ),
    // One fused operation retains a finite result after exact cancellation.
    Case::new(
        "fma overflow cancellation",
        FMA,
        [0xfbff_7bff, 0x4000_4000, 0x7bff_fbff],
        0xfbff_7bff,
    ),
    Case::new(
        "fma signed zeros",
        FMA,
        [0x8000_0000, 0x3c00_bc00, 0x8000_8000],
        0x8000_8000,
    ),
    // Selected halves, then per-source negation, give low 5 and high -0.5.
    Case::new(
        "add selected and negated",
        ADD_SELECT_NEG,
        ORDINARY,
        0xb800_4500,
    ),
    Case::new(
        "add selected, negated and clamped",
        ADD_SELECT_CLAMP,
        ORDINARY,
        0x0000_3c00,
    ),
    Case::new(
        "mul signed overflow clamped",
        MUL_CLAMP,
        [0xfbff_7bff, 0x4000_4000, 0],
        0x0000_3c00,
    ),
    // Low (-2)*(-3)+2 = 8; high 1*(0.5)+1 = 1.5.
    Case::new(
        "fma selected and negated",
        FMA_SELECT_NEG,
        ORDINARY,
        0x3e00_4800,
    ),
    Case::new(
        "add aliases source one",
        ADD_ALIAS_SRC1,
        ORDINARY,
        0xbe00_4400,
    ),
    Case::new(
        "fma aliases source two",
        FMA_ALIAS_SRC2,
        ORDINARY,
        0x3c00_4000,
    ),
    // High selectors [1,0,0] distinguish SRC0 from SRC2 bit placement.
    // High = (-2)*3+(-1) = -7, low = 1*3-1 = 2.
    Case::new(
        "fma high selector source zero",
        FMA_HI_SELECT,
        ORDINARY,
        0xc700_4000,
    ),
];

fn put_word(code: &mut [u8], offset: usize, word: u32) {
    code[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
}

// Both templates and each operation come from LLVM-assembled original sources.
// Replacing only literal words and the complete operation plus its result
// move keeps instruction boundaries, bindings and operand selectors unchanged.
fn compute_program(case: Case) -> Vec<u8> {
    let mut code = CS.to_vec();
    assert_eq!(&code[CS_OP..CS_OP + OP_AND_MOVE], &ADD[..OP_AND_MOVE]);
    put_word(&mut code, 16, case.sources[1]);
    put_word(&mut code, 24, case.sources[2]);
    code[CS_OP..CS_OP + OP_AND_MOVE].copy_from_slice(&case.vertex[..OP_AND_MOVE]);
    code
}

fn pixel_program(case: Case, expected: u32) -> Vec<u8> {
    let mut code = PS.to_vec();
    assert_eq!(&code[PS_OP..PS_OP + OP_AND_MOVE], &ADD[..OP_AND_MOVE]);
    for (index, word) in case.sources.into_iter().chain([expected]).enumerate() {
        put_word(&mut code, 8 * index + 4, word);
    }
    code[PS_OP..PS_OP + OP_AND_MOVE].copy_from_slice(&case.vertex[..OP_AND_MOVE]);
    code
}

#[test]
fn both_cpu_references_match_independent_packed_words() {
    for &case in CASES {
        let code = compute_program(case);
        let input = vec![case.sources[0]; LANES];
        let expected = vec![case.expected; LANES];
        assert_eq!(
            xenora_ref::execute(&code, &input).unwrap(),
            expected,
            "{}",
            case.name
        );
        assert_eq!(
            independent_ref::execute(&code, &input).unwrap(),
            expected,
            "{}",
            case.name
        );
        assert_eq!(
            compile(Gfx1030, &code).unwrap().compute_output,
            Some(ComputeOutputMemory::LaneLocal)
        );
        assert!(
            compile_graphics(Gfx1030, case.vertex, VARYING_PS).is_ok(),
            "vertex {}",
            case.name
        );
        assert!(
            compile_graphics(Gfx1030, CONSTANT_VS, &pixel_program(case, case.expected)).is_ok(),
            "pixel {}",
            case.name
        );
    }
}

#[test]
fn mixed_lane_inputs_match_across_wave32_boundary() {
    let first = CASES[5];
    let second = CASES[6];
    assert_eq!(first.sources[1..], second.sources[1..]);
    let input: Vec<_> = (0..LANES)
        .map(|lane| {
            if lane % 2 == 0 {
                first.sources[0]
            } else {
                second.sources[0]
            }
        })
        .collect();
    let expected: Vec<_> = (0..LANES)
        .map(|lane| {
            if lane % 2 == 0 {
                first.expected
            } else {
                second.expected
            }
        })
        .collect();
    let code = compute_program(first);
    assert_eq!(xenora_ref::execute(&code, &input).unwrap(), expected);
    assert_eq!(independent_ref::execute(&code, &input).unwrap(), expected);
}

#[test]
fn nan_operands_and_results_remain_outside_reference_domain() {
    let cases = [
        Case::new("add quiet NaN", ADD, [0x3c00_7e01, 0x3c00_3c00, 0], 0),
        Case::new(
            "add high signaling NaN",
            ADD,
            [0x7d01_3c00, 0x3c00_3c00, 0],
            0,
        ),
        Case::new(
            "add source one high quiet NaN",
            ADD,
            [0x3c00_3c00, 0x7e01_3c00, 0],
            0,
        ),
        Case::new(
            "fma source two NaN",
            FMA,
            [0x3c00_3c00, 0x3c00_3c00, 0x3c00_7e01],
            0,
        ),
        Case::new(
            "clamped mul invalid result",
            MUL_CLAMP,
            [0x3c00_0000, 0x3c00_7c00, 0],
            0,
        ),
        Case::new(
            "add opposite infinities",
            ADD,
            [0x7c00_7c00, 0x3c00_fc00, 0],
            0,
        ),
        Case::new(
            "mul zero times infinity",
            MUL,
            [0x3c00_0000, 0x3c00_7c00, 0],
            0,
        ),
        Case::new(
            "fma zero times infinity",
            FMA,
            [0x3c00_0000, 0x3c00_7c00, 0x3c00_3c00],
            0,
        ),
        Case::new(
            "fma opposite infinities",
            FMA,
            [0x3c00_7c00, 0x3c00_3c00, 0x3c00_fc00],
            0,
        ),
        Case::new("min quiet NaN", MIN, [0x3c00_7e01, 0x3c00_3c00, 0], 0),
        Case::new("max quiet NaN", MAX, [0x3c00_7e01, 0x3c00_3c00, 0], 0),
    ];
    for case in cases {
        let code = compute_program(case);
        let reference = xenora_ref::execute(&code, &[case.sources[0]]).expect_err(case.name);
        assert_eq!(reference.offset, CS_OP, "{}", case.name);
        let independent = independent_ref::execute(&code, &[case.sources[0]]).expect_err(case.name);
        assert!(
            independent.starts_with("0x1c:"),
            "{}: {independent}",
            case.name
        );
    }
}

#[test]
fn refuses_unsupported_packed_sources_and_truncated_instructions() {
    let compute_refuses = |code: &[u8]| {
        assert!(
            matches!(compile(Gfx1030, code), Err(CompileError::Decode(e)) if e.offset == CS_OP)
        );
        assert_eq!(
            xenora_ref::execute(code, &[ORDINARY[0]])
                .unwrap_err()
                .offset,
            CS_OP
        );
        assert!(
            independent_ref::execute(code, &[ORDINARY[0]])
                .unwrap_err()
                .starts_with("0x1c:")
        );
    };
    let graphics_refuses = |vertex: &[u8], pixel: &[u8], stage: &str, offset: usize| {
        let error = compile_graphics(Gfx1030, vertex, pixel).unwrap_err();
        assert!(
            matches!(error, CompileError::GraphicsStage { stage: actual, error: ref e }
            if actual == stage && matches!(e.as_ref(), CompileError::Decode(decode) if decode.offset == offset)),
            "{error}"
        );
    };
    for (fixture, third_field_bit) in [(ADD, 18), (FMA, 26)] {
        let case = Case::new("malformed", fixture, ORDINARY, 0);
        // Clear the VGPR selector bit of SRC0/SRC1/SRC2, or change the binary
        // instruction's unused SRC2 selector away from canonical inline zero.
        for field in [8, 17, third_field_bit] {
            let mut code = compute_program(case);
            let mut pixel = pixel_program(case, 0);
            let mut vertex = fixture.to_vec();
            for (bytes, operation) in [(&mut code, CS_OP), (&mut pixel, PS_OP), (&mut vertex, 0)] {
                let word_offset = operation + 4;
                let word =
                    u32::from_le_bytes(bytes[word_offset..word_offset + 4].try_into().unwrap());
                put_word(bytes, word_offset, word ^ (1 << field));
            }
            compute_refuses(&code);
            graphics_refuses(&vertex, VARYING_PS, "vertex", 0);
            graphics_refuses(CONSTANT_VS, &pixel, "pixel", PS_OP);
        }
        let code = compute_program(case);
        let pixel = pixel_program(case, 0);
        compute_refuses(&code[..CS_OP + 4]);
        graphics_refuses(&fixture[..4], VARYING_PS, "vertex", 0);
        graphics_refuses(CONSTANT_VS, &pixel[..PS_OP + 4], "pixel", PS_OP);
    }
}

#[test]
#[ignore = "requires native Metal device with API and shader validation"]
fn native_packed_edges_match_in_compute_vertex_and_pixel_stages() {
    let gpu = NativeCompute::new().expect("native Metal device");
    for &case in CASES {
        let code = compute_program(case);
        let shader = compile(Gfx1030, &code).expect("compile compute");
        let words = gpu
            .run_words(&shader.msl, ENTRY_POINT, &[case.sources[0]; LANES])
            .expect("compute readback");
        assert_eq!(words, vec![case.expected; LANES], "compute {}", case.name);
        for (vertex, pixel, expected_color_word, rgba) in [
            (case.vertex, VARYING_PS.to_vec(), case.expected, MATCH),
            (
                CONSTANT_VS,
                pixel_program(case, case.expected),
                case.expected,
                MATCH,
            ),
            (
                case.vertex,
                VARYING_PS.to_vec(),
                case.expected ^ 1,
                MISMATCH,
            ),
            (
                CONSTANT_VS,
                pixel_program(case, case.expected ^ 1),
                case.expected,
                MISMATCH,
            ),
        ] {
            let shader = compile_graphics(Gfx1030, vertex, &pixel).expect("compile graphics");
            let [a, b, c] = case.sources;
            let colors = [a, b, c, expected_color_word].map(f32::from_bits);
            assert!(
                colors.iter().all(|x| x.is_finite()),
                "{} vertex ABI",
                case.name
            );
            let pixels = gpu
                .render_rgba8(
                    &shader.msl,
                    [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT],
                    &POSITIONS,
                    &[colors; 3],
                    [4, 4],
                    CLEAR,
                )
                .expect("graphics readback");
            assert_eq!(pixels, rgba.repeat(16), "{} {:?}", case.name, rgba);
        }
    }
    let first = CASES[5];
    let second = CASES[6];
    let input: Vec<_> = (0..LANES)
        .map(|lane| {
            if lane % 2 == 0 {
                first.sources[0]
            } else {
                second.sources[0]
            }
        })
        .collect();
    let expected: Vec<_> = (0..LANES)
        .map(|lane| {
            if lane % 2 == 0 {
                first.expected
            } else {
                second.expected
            }
        })
        .collect();
    let shader = compile(Gfx1030, &compute_program(first)).unwrap();
    assert_eq!(
        gpu.run_words(&shader.msl, ENTRY_POINT, &input).unwrap(),
        expected
    );
}
