// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_decoder::{ScalarBitTestOp, ScalarCompareOp, ScalarImmediateCompareOp};
use xenora_shader::{Architecture::Gfx1030, CompileError, compile_graphics};

const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");

macro_rules! stages {
    ($family:literal) => {
        (
            include_bytes!(concat!(
                "../../../fixtures/rdna2/titan-graphics-compare-fixtures/",
                $family,
                "-vs.bin"
            )) as &[u8],
            include_bytes!(concat!(
                "../../../fixtures/rdna2/titan-graphics-compare-fixtures/",
                $family,
                "-ps.bin"
            )) as &[u8],
        )
    };
}

#[test]
fn all_thirty_compare_forms_lower_in_each_stage() {
    for pixel_stage in [false, true] {
        let mut disassembly = String::new();
        for (vs, ps) in [
            stages!("sopc-signed"),
            stages!("sopc-unsigned"),
            stages!("sopk-signed"),
            stages!("sopk-unsigned"),
            stages!("wide-bits"),
        ] {
            let (vertex, pixel) = if pixel_stage {
                (VARYING_VS, ps)
            } else {
                (vs, VARYING_PS)
            };
            disassembly.push_str(
                &compile_graphics(Gfx1030, vertex, pixel)
                    .unwrap()
                    .disassembly,
            );
        }
        for op in ScalarCompareOp::ALL {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
        for op in ScalarBitTestOp::ALL {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
        for op in ScalarImmediateCompareOp::ALL {
            assert!(disassembly.contains(op.mnemonic()), "{}", op.mnemonic());
        }
    }
}

fn inject(code: &[u8], offset: usize, words: &[u32]) -> Vec<u8> {
    let mut program = code[..offset].to_vec();
    for word in words {
        program.extend_from_slice(&word.to_le_bytes());
    }
    program.extend_from_slice(&code[offset..]);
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
fn scalar_compares_refuse_reserved_and_unknown_sources_including_pair_high_halves() {
    // Fresh gfx1030 LLVM words for reserved SGPR/VCC, pair base and bit index.
    for words in [
        &[0xbf06810b][..],                         // s_cmp_eq_u32 s11, 1
        &[0xbf06816a][..],                         // s_cmp_eq_u32 vcc_lo, 1
        &[0xbf060b81][..],                         // reserved second 32-bit source
        &[0xbf066a81][..],                         // VCC as second 32-bit source
        &[0xbf120c0a][..],                         // s_cmp_eq_u64 s[10:11], s[12:13]
        &[0xbe8c0381, 0xbe8d0380, 0xbf120a0c][..], // reserved second pair
        &[0xbe8c0381, 0xbe8d0380, 0xbf0f0b0c][..], // reserved wide bit index
        &[0xbe8c0381, 0xbf0d0b0c][..],             // bit index s11
        &[0xbf0d0c0b][..],                         // bit-test data s11
        &[0xb48b0001][..],                         // s_cmpk_eq_u32 s11, 1
    ] {
        let vertex = inject(VARYING_VS, 0, words);
        assert_verify(
            &vertex,
            VARYING_PS,
            "vertex",
            (words.len() - 1) * 4,
            "reserved",
        );
    }
    for words in [
        &[0xbf06810c][..],             // uninitialized first 32-bit source
        &[0xbf060c81][..],             // uninitialized second 32-bit source
        &[0xbe8c0381, 0xbf120c0c][..], // s13 high half uninitialized
        &[0xbe8c0381, 0xbe8d0380, 0xbe8e0381, 0xbf120e0c][..], // right high half
        &[0xbe8c0381, 0xbf0d0d0c][..], // uninitialized bit index s13
        &[0xbe900380, 0xbe8c0381, 0xbf0f100c][..], // wide bit-test high half
        &[0xb48c0001][..],             // unknown SOPK comparison source
    ] {
        let vertex = inject(VARYING_VS, 0, words);
        assert_verify(
            &vertex,
            VARYING_PS,
            "vertex",
            (words.len() - 1) * 4,
            "scalar source is uninitialized",
        );
    }
}

#[test]
fn malformed_pair_and_special_operand_encodings_still_refuse_at_decode() {
    // Odd or out-of-range pair bases; inline bit index; special SOPK source.
    for word in [
        0xbf120c0d, 0xbf126a0c, 0xbf0f100d, 0xbf0f800c, 0xb4ea0001, 0xbf06ffff,
    ] {
        let vertex = inject(VARYING_VS, 0, &[word]);
        let error = compile_graphics(Gfx1030, &vertex, VARYING_PS).unwrap_err();
        assert!(
            matches!(error, CompileError::GraphicsStage{stage:"vertex",error:ref inner}
                if matches!(inner.as_ref(),CompileError::Decode(decode) if decode.offset==0)),
            "{error}"
        );
    }
}

#[test]
fn compare_scc_is_stage_local_and_comparisons_refuse_after_export() {
    // An inline comparison requires no preexisting SCC, but the vertex SCC
    // cannot initialize a pixel-stage conditional select or scalar source.
    let vertex = inject(VARYING_VS, 0, &[0xbe8c0381, 0xbf068181]);
    let pixel = inject(VARYING_PS, 0, &[0xbf06810c]);
    assert_verify(
        &vertex,
        &pixel,
        "pixel",
        0,
        "scalar source is uninitialized",
    );
    let pixel = inject(VARYING_PS, 0, &[0x850c8081]);
    assert_verify(&vertex, &pixel, "pixel", 0, "uninitialized SCC");

    let offset = VARYING_PS.len() - 4;
    for word in [0xbf068181, 0xbf120c0c, 0xbf0d0d0c, 0xbf0f100c, 0xb48c0001] {
        let pixel = inject(VARYING_PS, offset, &[word]);
        assert_verify(VARYING_VS, &pixel, "pixel", offset, "unsupported");
    }
}
