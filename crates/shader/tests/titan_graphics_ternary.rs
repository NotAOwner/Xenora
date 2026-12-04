// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_shader::{Architecture::Gfx1030, CompileError, compile_graphics};

const VS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-ternary-fixtures/ternary-vs.bin");
const PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-ternary-fixtures/ternary-ps.bin");
const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const FIRST_TERNARY: usize = 0x50;
const FIRST_BYTES: [u8; 8] = [0x18, 0x00, 0x48, 0xd5, 0x0b, 0x23, 0x46, 0x04];

const MNEMONICS: [&str; 17] = [
    "v_bfe_u32",
    "v_bfe_i32",
    "v_bfi_b32",
    "v_alignbit_b32",
    "v_alignbyte_b32",
    "v_min3_i32",
    "v_min3_u32",
    "v_max3_i32",
    "v_max3_u32",
    "v_med3_i32",
    "v_med3_u32",
    "v_lshl_add_u32",
    "v_add_lshl_u32",
    "v_add3_u32",
    "v_lshl_or_b32",
    "v_and_or_b32",
    "v_or3_b32",
];

#[test]
fn all_default_integer_ternary_forms_lower_in_both_graphics_stages() {
    for (vertex, pixel) in [(VS, VARYING_PS), (VARYING_VS, PS)] {
        let compiled = compile_graphics(Gfx1030, vertex, pixel).unwrap();
        for mnemonic in MNEMONICS {
            assert!(compiled.disassembly.contains(mnemonic), "{mnemonic}");
        }
        assert_eq!(compiled.ir.matches("ternary.").count(), 24);
        assert!(compiled.ir.contains("ternary.BfeI32"));
        assert!(compiled.ir.contains("ternary.AlignByteB32"));
        assert!(
            compiled
                .msl
                .contains("as_type<float>(as_type<uint>(min(min(as_type<int>")
        );
    }
}

fn set_source(pixel: &mut [u8], shift: u32, selector: u32) {
    let index = FIRST_TERNARY + 4;
    let mut word = u32::from_le_bytes(pixel[index..index + 4].try_into().unwrap());
    word = (word & !(0x1ff << shift)) | (selector << shift);
    pixel[index..index + 4].copy_from_slice(&word.to_le_bytes());
}

fn assert_pixel_verify(pixel: &[u8], offset: usize, reason: &str) {
    let error = compile_graphics(Gfx1030, VARYING_VS, pixel).unwrap_err();
    assert!(
        matches!(error, CompileError::GraphicsStage { stage: "pixel", error: ref inner }
        if matches!(inner.as_ref(), CompileError::Verify { offset: actual, reason: why }
        if *actual == offset && why.contains(reason))),
        "{error}"
    );
}

fn assert_pixel_decode(pixel: &[u8]) {
    let error = compile_graphics(Gfx1030, VARYING_VS, pixel).unwrap_err();
    assert!(
        matches!(error, CompileError::GraphicsStage { stage: "pixel", error: ref inner }
        if matches!(inner.as_ref(), CompileError::Decode(decode) if decode.offset == FIRST_TERNARY)),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .contains("expected three VGPR sources and no modifiers"),
        "{error}"
    );
}

#[test]
fn refuses_reserved_destinations_and_all_uninitialized_ternary_sources() {
    assert_eq!(&PS[FIRST_TERNARY..FIRST_TERNARY + 8], &FIRST_BYTES);
    for dst in [0, 1] {
        let mut pixel = PS.to_vec();
        pixel[FIRST_TERNARY] = dst;
        assert_pixel_verify(&pixel, FIRST_TERNARY, "pixel VGPRs 0 and 1 are reserved");
    }
    for shift in [0, 9, 18] {
        for source in [256, 257, 510] {
            let mut pixel = PS.to_vec();
            set_source(&mut pixel, shift, source);
            assert_pixel_verify(
                &pixel,
                FIRST_TERNARY,
                "source VGPR is uninitialized or reserved",
            );
        }
    }
}

#[test]
fn refuses_unsupported_modifiers_and_non_vector_selectors() {
    assert_eq!(&PS[FIRST_TERNARY..FIRST_TERNARY + 8], &FIRST_BYTES);
    for bit in [8, 9, 10, 11, 12, 13, 14, 15, 59, 60, 61, 62, 63] {
        let mut pixel = PS.to_vec();
        pixel[FIRST_TERNARY + bit / 8] ^= 1 << (bit % 8);
        assert_pixel_decode(&pixel);
    }
    for shift in [0, 9, 18] {
        for selector in [8, 129, 255] {
            let mut pixel = PS.to_vec();
            set_source(&mut pixel, shift, selector);
            assert_pixel_decode(&pixel);
        }
    }
}

#[test]
fn refuses_ternary_instruction_after_final_export() {
    let offset = PS.len() - 4;
    let mut pixel = PS[..offset].to_vec();
    pixel.extend_from_slice(&FIRST_BYTES);
    pixel.extend_from_slice(&PS[offset..]);
    assert_pixel_verify(
        &pixel,
        offset,
        "instruction is unsupported at this point in the graphics stage",
    );
}

#[test]
fn preserves_refusal_of_floating_point_ternary_form() {
    // LLVM gfx1030 v_med3_f32 v24, v11, v17, v17 is a different decoded family.
    let mut pixel = PS.to_vec();
    pixel[FIRST_TERNARY..FIRST_TERNARY + 8]
        .copy_from_slice(&[0x18, 0x00, 0x57, 0xd5, 0x0b, 0x23, 0x46, 0x04]);
    assert_pixel_verify(
        &pixel,
        FIRST_TERNARY,
        "instruction is unsupported at this point in the graphics stage",
    );
}
