// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_decoder::{ScalarAluOp, ScalarImmediateOp, ScalarUnaryOp, VectorAluOp};
use xenora_shader::{Architecture::Gfx1030, CompileError, compile_graphics};

const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");

macro_rules! stages {
    ($family:literal) => {
        (
            include_bytes!(concat!(
                "../../../fixtures/rdna2/titan-static-scalar-fixtures/",
                $family,
                "-vs.bin"
            )) as &[u8],
            include_bytes!(concat!(
                "../../../fixtures/rdna2/titan-static-scalar-fixtures/",
                $family,
                "-ps.bin"
            )) as &[u8],
        )
    };
}

#[test]
fn every_bounded_scalar_form_lowers_in_each_graphics_stage() {
    for use_pixel in [false, true] {
        let mut disassembly = String::new();
        for (vs, ps) in [
            stages!("unary"),
            stages!("arithmetic"),
            stages!("logic"),
            stages!("wide"),
            stages!("immediate"),
            stages!("vector"),
        ] {
            let (vertex, pixel) = if use_pixel {
                (VARYING_VS, ps)
            } else {
                (vs, VARYING_PS)
            };
            let compiled = compile_graphics(Gfx1030, vertex, pixel).unwrap();
            disassembly.push_str(&compiled.disassembly);
            assert!(compiled.msl.contains("as_type<float>"));
        }
        for op in ScalarUnaryOp::ALL
            .into_iter()
            .filter(|op| !op.writes_exec())
        {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
        for op in ScalarAluOp::ALL {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
        for op in ScalarImmediateOp::ALL {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
        for op in [
            VectorAluOp::MulI32I24,
            VectorAluOp::MulHiI32I24,
            VectorAluOp::MulU32U24,
            VectorAluOp::MulHiU32U24,
            VectorAluOp::MinI32,
            VectorAluOp::MaxI32,
            VectorAluOp::MinU32,
            VectorAluOp::MaxU32,
            VectorAluOp::XnorB32,
            VectorAluOp::AddNcU32,
            VectorAluOp::SubNcU32,
            VectorAluOp::SubrevNcU32,
            VectorAluOp::LshlrevB32,
            VectorAluOp::LshrrevB32,
            VectorAluOp::AshrrevI32,
        ] {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
    }
}

fn inject(stage: &[u8], offset: usize, words: &[u32]) -> Vec<u8> {
    let mut program = stage[..offset].to_vec();
    for word in words {
        program.extend_from_slice(&word.to_le_bytes());
    }
    program.extend_from_slice(&stage[offset..]);
    program
}

fn assert_verify(vertex: &[u8], pixel: &[u8], stage: &str, offset: usize, reason: &str) {
    let error = compile_graphics(Gfx1030, vertex, pixel).unwrap_err();
    assert!(
        matches!(error, CompileError::GraphicsStage { stage: actual, error: ref inner }
        if actual == stage && matches!(inner.as_ref(), CompileError::Verify { offset: actual, reason: why }
        if *actual == offset && why.contains(reason))),
        "{error}"
    );
}

#[test]
fn rejects_reserved_and_uninitialized_scalar_sources_and_destinations() {
    // gfx1030 LLVM encodings for MOV to/from resource registers or special state,
    // uninitialized s13, and VOP2/V_MOV source s12.
    for word in [0xbe8b0381, 0xbe8c030b, 0xbeea0381, 0xbe8c036a, 0xbefe0381] {
        let vertex = inject(VARYING_VS, 0, &[word]);
        assert_verify(&vertex, VARYING_PS, "vertex", 0, "reserved");
    }
    for word in [0xbe8c030d, 0x7e28020c, 0x4e36080c, 0xb78c0001, 0xb80c0001] {
        let vertex = inject(VARYING_VS, 0, &[word]);
        assert_verify(
            &vertex,
            VARYING_PS,
            "vertex",
            0,
            "scalar source is uninitialized",
        );
    }
}

#[test]
fn unknown_scc_and_stage_local_scalar_state_are_enforced() {
    for word in [0x850c8081, 0x820c8081, 0xb10c0001] {
        let pixel = inject(VARYING_PS, 0, &[word]);
        assert_verify(VARYING_VS, &pixel, "pixel", 0, "uninitialized SCC");
    }

    // False CMOVK leaves s12 unknown despite known SCC from NOT; a later read fails.
    let pixel = inject(VARYING_PS, 0, &[0xbe8d07c1, 0xb10c0001, 0x7e28020c]);
    assert_verify(
        VARYING_VS,
        &pixel,
        "pixel",
        8,
        "scalar source is uninitialized",
    );

    let vertex = inject(VARYING_VS, 0, &[0xbe8c0381, 0xbe8d07c1]);
    let pixel = inject(VARYING_PS, 0, &[0x7e28020c]);
    assert_verify(
        &vertex,
        &pixel,
        "pixel",
        0,
        "scalar source is uninitialized",
    );
    let pixel = inject(VARYING_PS, 0, &[0x850c8081]);
    assert_verify(&vertex, &pixel, "pixel", 0, "uninitialized SCC");
}

#[test]
fn rejects_scalar_exec_control_and_post_export_and_reserved_pixel_vgpr() {
    let vertex = inject(VARYING_VS, 0, &[0xbe8c3c81]);
    assert_verify(&vertex, VARYING_PS, "vertex", 0, "unsupported");
    // A zero-displacement s_branch targets the next instruction and has
    // no effect on the translated vertex program.
    let vertex = inject(VARYING_VS, 0, &[0xbf820000]);
    assert_eq!(
        compile_graphics(Gfx1030, &vertex, VARYING_PS).unwrap().msl,
        compile_graphics(Gfx1030, VARYING_VS, VARYING_PS)
            .unwrap()
            .msl,
    );
    // s_cmp_eq_u32 1, 1 now initializes SCC in the bounded graphics lift.
    let vertex = inject(VARYING_VS, 0, &[0xbf068181]);
    assert!(compile_graphics(Gfx1030, &vertex, VARYING_PS).is_ok());
    let offset = VARYING_PS.len() - 4;
    let pixel = inject(VARYING_PS, offset, &[0xbe8c0381]);
    assert_verify(VARYING_VS, &pixel, "pixel", offset, "unsupported");
    for move_word in [0x7e00020c, 0x7e02020c] {
        let pixel = inject(VARYING_PS, 0, &[0xbe8c0381, move_word]);
        assert_verify(
            VARYING_VS,
            &pixel,
            "pixel",
            4,
            "pixel VGPRs 0 and 1 are reserved",
        );
    }
}
