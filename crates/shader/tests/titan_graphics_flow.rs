// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_decoder::DecodeErrorKind;
use xenora_shader::{Architecture::Gfx1030, CompileError, compile_graphics};

const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
macro_rules! fixture {
    ($name:literal) => {
        include_bytes!(concat!(
            "../../../fixtures/rdna2/titan-graphics-flow-fixtures/",
            $name,
            ".bin"
        ))
        .as_slice()
    };
}
const LOOP_VS: &[u8] = fixture!("loop-vs");
const LOOP_PS: &[u8] = fixture!("loop-ps");

fn instantiate(code: &[u8], trips: u32, expected: u32) -> Vec<u8> {
    let (words, trailing) = code.as_chunks::<4>();
    assert!(trailing.is_empty());
    let mut result = code.to_vec();
    for (marker, replacement) in [(3u32, trips), (9, expected)] {
        let mut indices = words
            .iter()
            .enumerate()
            .filter(|(_, word)| **word == marker.to_le_bytes());
        let (index, _) = indices.next().unwrap();
        assert!(indices.next().is_none());
        result[index * 4..index * 4 + 4].copy_from_slice(&replacement.to_le_bytes());
    }
    result
}

#[test]
fn bounded_loop_and_forward_edges_materialize_exact_stage_local_scalars() {
    // LLVM-derived byte offsets of materializations of s12, s13, s14 and s15.
    for (stage, base, offsets) in [
        ("vertex", LOOP_VS, [0x48, 0x58, 0x60, 0x70]),
        ("pixel", LOOP_PS, [0x4c, 0x5c, 0x64, 0x74]),
    ] {
        for (trips, sum) in [(0, 0), (1, 3), (3, 9), (7, 21), (100, 300)] {
            let code = instantiate(base, trips, sum);
            let (vertex, pixel) = if stage == "vertex" {
                (code.as_slice(), VARYING_PS)
            } else {
                (VARYING_VS, code.as_slice())
            };
            let shader = compile_graphics(Gfx1030, vertex, pixel).unwrap();
            let (vertex_ir, pixel_ir) = shader.ir.split_once("pixel:\n").unwrap();
            let ir = if stage == "vertex" {
                vertex_ir
            } else {
                pixel_ir
            };
            for (offset, bits) in offsets.into_iter().zip([sum, 0, 5, 1]) {
                assert!(
                    ir.lines()
                        .any(|line| line.starts_with(&format!("{offset:04x}:"))
                            && line.contains(&format!("const.f32 0x{bits:08x}"))),
                    "{stage} trips={trips} at {offset:04x}\n{ir}"
                );
            }
            assert!(shader.disassembly.contains("s_branch"));
            assert!(shader.disassembly.contains("s_cbranch_scc0"));
            assert!(!shader.msl.contains("while (") && !shader.msl.contains("goto "));
        }
    }
}

fn verify_refusal(vertex: &[u8], pixel: &[u8], stage: &str, offset: usize, reason: &str) {
    let error = compile_graphics(Gfx1030, vertex, pixel).unwrap_err();
    assert!(
        matches!(error,CompileError::GraphicsStage{stage:actual,error:ref inner} if actual==stage && matches!(inner.as_ref(),CompileError::Verify{offset:actual,reason:why} if *actual==offset && why.contains(reason))),
        "{error}"
    );
}

#[test]
fn invalid_edges_are_rejected_even_when_untaken() {
    for (code, offset, reason) in [
        (fixture!("cross-vector-vs"), 4, "crosses an unsupported"),
        (fixture!("untaken-cross-vs"), 12, "crosses an unsupported"),
        (fixture!("back-vector-vs"), 0, "crosses an unsupported"),
        (fixture!("reserved-vs"), 4, "reserved"),
        (fixture!("reserved-pair-vs"), 4, "reserved"),
        (fixture!("reserved-source-vs"), 4, "reserved"),
        (fixture!("exec-write-vs"), 4, "reserved"),
        (fixture!("early-end-vs"), 4, "crosses an unsupported"),
        (fixture!("after-export-vs"), 8, "export suffix"),
        (fixture!("past-export-vs"), 0, "export suffix"),
        (fixture!("exec-branch-vs"), 0, "EXEC and VCC branches"),
        (fixture!("vcc-branch-vs"), 0, "EXEC and VCC branches"),
    ] {
        verify_refusal(code, VARYING_PS, "vertex", offset, reason);
    }
    verify_refusal(
        VARYING_VS,
        fixture!("skip-pair-ps"),
        "pixel",
        4,
        "crosses an unsupported",
    );
    // SCC is true, so even the untaken edge to P2 must be rejected.
    verify_refusal(
        VARYING_VS,
        fixture!("p2-target-ps"),
        "pixel",
        8,
        "second interpolation phase",
    );
}

#[test]
fn unknown_scc_nontermination_and_executed_path_initialization_refuse() {
    verify_refusal(
        fixture!("unknown-scc-vs"),
        VARYING_PS,
        "vertex",
        0,
        "uninitialized SCC",
    );
    verify_refusal(
        fixture!("nontermination-vs"),
        VARYING_PS,
        "vertex",
        0,
        "lifting budget",
    );
    verify_refusal(
        fixture!("uninitialized-vs"),
        VARYING_PS,
        "vertex",
        8,
        "scalar source is uninitialized",
    );
    // The vertex loop initializes SCC, but the pixel stage begins separately.
    verify_refusal(
        LOOP_VS,
        fixture!("unknown-scc-ps"),
        "pixel",
        0,
        "uninitialized SCC",
    );
}

#[test]
fn decoder_still_rejects_outside_and_literal_targets() {
    for (code, target) in [
        (fixture!("literal-target-vs"), 8),
        (fixture!("outside-target-vs"), 131_072),
        (fixture!("end-target-vs"), 24),
    ] {
        let error = compile_graphics(Gfx1030, code, VARYING_PS).unwrap_err();
        assert!(
            matches!(error,CompileError::GraphicsStage{stage:"vertex",error:ref inner} if matches!(inner.as_ref(),CompileError::Decode(decode) if decode.offset==0 && decode.kind==DecodeErrorKind::InvalidBranchTarget{target})),
            "{error}"
        );
    }
}
