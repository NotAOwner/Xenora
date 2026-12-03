// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_shader::{Architecture::Gfx1030, CompileError, compile_graphics};

const VS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-graphics-binary-fixtures/titan-graphics-binary-vs.bin"
);
const PS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-graphics-binary-fixtures/titan-graphics-binary-ps.bin"
);
const CONSTANT_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-constant-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const FIRST_ADD: usize = 0x4c;
const FIRST_ADD_BYTES: [u8; 8] = [0x14, 0, 0x25, 0xd5, 8, 0x13, 2, 2];

#[test]
fn every_bounded_integer_vop3_binary_form_lowers_in_both_graphics_stages() {
    let mnemonics = [
        "v_add_nc_u32_e64",
        "v_sub_nc_u32_e64",
        "v_subrev_nc_u32_e64",
        "v_min_i32_e64",
        "v_max_i32_e64",
        "v_min_u32_e64",
        "v_max_u32_e64",
        "v_lshrrev_b32_e64",
        "v_ashrrev_i32_e64",
        "v_lshlrev_b32_e64",
        "v_and_b32_e64",
        "v_or_b32_e64",
        "v_xor_b32_e64",
        "v_xnor_b32_e64",
        "v_mul_i32_i24_e64",
        "v_mul_hi_i32_i24_e64",
        "v_mul_u32_u24_e64",
        "v_mul_hi_u32_u24_e64",
        "v_mul_lo_u32",
        "v_mul_hi_u32",
        "v_mul_hi_i32",
    ];
    for (vertex, pixel) in [(VS, VARYING_PS), (CONSTANT_VS, PS)] {
        let compiled = compile_graphics(Gfx1030, vertex, pixel).expect("compile graphics fixture");
        for mnemonic in mnemonics {
            assert!(compiled.disassembly.contains(mnemonic), "{mnemonic}");
        }
        assert!(compiled.ir.contains("binary.MulHiSigned"));
        assert!(compiled.ir.contains("binary.ArithmeticShiftRight"));
        assert!(compiled.msl.contains("mulhi(as_type<int>"));
    }
}

#[test]
fn rejects_reserved_and_uninitialized_vop3_operands() {
    assert_eq!(&PS[FIRST_ADD..FIRST_ADD + 8], &FIRST_ADD_BYTES);
    for (index, value, reason) in [
        (FIRST_ADD, 0, "pixel VGPRs 0 and 1 are reserved"),
        (FIRST_ADD, 1, "pixel VGPRs 0 and 1 are reserved"),
        (
            FIRST_ADD + 4,
            254,
            "source VGPR is uninitialized or reserved",
        ),
    ] {
        let mut pixel = PS.to_vec();
        pixel[index] = value;
        let error = compile_graphics(Gfx1030, CONSTANT_VS, &pixel).unwrap_err();
        assert!(
            matches!(error, CompileError::GraphicsStage { stage: "pixel", error: ref inner }
            if matches!(inner.as_ref(), CompileError::Verify { offset: FIRST_ADD, reason: actual } if actual.contains(reason))),
            "{error}"
        );
    }
}

#[test]
fn rejects_modified_and_non_vgpr_integer_vop3_forms() {
    let multiply = [0x14, 0, 0x69, 0xd5, 0x0e, 0x1f, 2, 2];
    for instruction in [FIRST_ADD_BYTES, multiply] {
        let offset = PS.windows(8).position(|word| word == instruction).unwrap();
        for (word_offset, field) in [
            (0, 1u32 << 15), // CLAMP
            (4, 1u32 << 8),  // SRC0 becomes a scalar selector
            (4, 1u32 << 17), // SRC1 becomes a scalar selector
            (4, 1u32 << 18), // unused SRC2 becomes inline one
        ] {
            let mut pixel = PS.to_vec();
            let start = offset + word_offset;
            let word = u32::from_le_bytes(pixel[start..start + 4].try_into().unwrap());
            pixel[start..start + 4].copy_from_slice(&(word ^ field).to_le_bytes());
            let error = compile_graphics(Gfx1030, CONSTANT_VS, &pixel).unwrap_err();
            assert!(
                matches!(error, CompileError::GraphicsStage { stage: "pixel", error: ref inner }
                if matches!(inner.as_ref(), CompileError::Decode(decode) if decode.offset == offset)),
                "{error}"
            );
            assert!(
                error
                    .to_string()
                    .contains("expected two VGPR sources and no modifiers"),
                "{error}"
            );
        }
    }
}

#[test]
fn keeps_float_and_post_export_refusals() {
    let mut float = PS.to_vec();
    float[FIRST_ADD + 2] = 0x03; // V_ADD_F32 e64, not integer V_ADD_NC_U32.
    assert!(compile_graphics(Gfx1030, CONSTANT_VS, &float).is_err());

    let mut post_export = PS[..PS.len() - 4].to_vec();
    post_export.extend_from_slice(&FIRST_ADD_BYTES);
    post_export.extend_from_slice(&PS[PS.len() - 4..]);
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &post_export).unwrap_err();
    assert!(
        error.to_string().contains("instruction is unsupported"),
        "{error}"
    );
}
