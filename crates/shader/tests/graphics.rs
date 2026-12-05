// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_shader::{Architecture::Gfx1030, CompileError, compile, compile_graphics};

const CONSTANT_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-constant-vs.bin");
const CONSTANT_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-constant-ps.bin");
const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const TRANSFORM_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-transform-vs.bin");
const END: &[u8] = &[0x00, 0x00, 0x81, 0xbf];

#[test]
fn compiles_image_sample_lz_in_pixel_shader_and_emits_msl_texture_sampling() {
    // VS: simple passthrough that exports pos0 from v[0:3] and param0 from v[4:7]
    let vs_bytes = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");

    // PS that samples a texture at (u, v) and exports color to mrt0:
    // v_interp_p1_f32_e32 v2, v0, attr0.x
    // v_interp_p2_f32_e32 v2, v1, attr0.x
    // v_interp_p1_f32_e32 v3, v0, attr0.y
    // v_interp_p2_f32_e32 v3, v1, attr0.y
    // image_sample_lz v[4:7], v[2:3], s[0:7], s[8:11] dmask:0xf dim:SQ_RSRC_IMG_2D
    // exp mrt0, v4, v5, v6, v7 done vm
    // s_endpgm
    let mut ps_bytes = Vec::new();
    // attr0.x interp p1 & p2
    ps_bytes.extend_from_slice(&[0x00, 0x00, 0x08, 0xc8]); // v_interp_p1_f32_e32 v2, v0, attr0.x
    ps_bytes.extend_from_slice(&[0x01, 0x00, 0x09, 0xc8]); // v_interp_p2_f32_e32 v2, v1, attr0.x
    // attr0.y interp p1 & p2
    ps_bytes.extend_from_slice(&[0x00, 0x01, 0x0c, 0xc8]); // v_interp_p1_f32_e32 v3, v0, attr0.y
    ps_bytes.extend_from_slice(&[0x01, 0x01, 0x0d, 0xc8]); // v_interp_p2_f32_e32 v3, v1, attr0.y
    // image_sample_lz v[4:7], v[2:3], s[0:7], s[8:11] dmask:0xf dim:SQ_RSRC_IMG_2D
    ps_bytes.extend_from_slice(&[0x08, 0x0f, 0x9c, 0xf0, 0x02, 0x04, 0x40, 0x00]);
    // exp mrt0, v4, v5, v6, v7 done vm
    ps_bytes.extend_from_slice(&[0x0f, 0x18, 0x00, 0xf8, 0x04, 0x05, 0x06, 0x07]);
    // s_endpgm
    ps_bytes.extend_from_slice(&[0x00, 0x00, 0x81, 0xbf]);

    let compiled = compile_graphics(Gfx1030, vs_bytes, &ps_bytes)
        .expect("compile graphics with texture sampling");

    assert_eq!(compiled.compute_output, None);
    assert!(compiled.ir.contains("sample_lz.2d.f32 tex0, samp0"));
    assert!(
        compiled
            .msl
            .contains("texture2d<float, access::sample> tex0 [[texture(0)]]")
    );
    assert!(compiled.msl.contains("sampler samp0 [[sampler(0)]]"));
    assert!(compiled.msl.contains("tex0.sample(samp0, float2("));
}

#[test]
fn compiles_smem_constant_buffer_loads_into_metal_constant_buffers() {
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-cbv-ps.bin");
    let compiled = compile_graphics(Gfx1030, CONSTANT_VS, pixel).expect("compile CBV fixture");

    assert_eq!(compiled.graphics_constant_buffer_bytes, [16, 0, 0, 0]);
    assert!(
        compiled.ir.contains("load.cbv0.u32 byte 0x0"),
        "{}",
        compiled.ir
    );
    assert!(
        compiled
            .msl
            .contains("constant uint* xenora_cbv0 [[buffer(0)]]"),
        "{}",
        compiled.msl
    );
    assert!(
        compiled.msl.contains("as_type<float>(xenora_cbv0[0])"),
        "{}",
        compiled.msl
    );
    assert!(
        compiled.msl.contains("as_type<float>(xenora_cbv0[3])"),
        "{}",
        compiled.msl
    );
}

#[test]
fn compiles_smem_dword_and_dwordx2_constant_buffer_loads() {
    let dword = [
        0x0e, 0x0b, 0x20, 0xf4, 0x10, 0x00, 0x00, 0xfa, 0x7f, 0xc0, 0x8c, 0xbf, 0x2c, 0x02, 0x04,
        0x7e, 0x80, 0x02, 0x06, 0x7e, 0x80, 0x02, 0x08, 0x7e, 0xf2, 0x02, 0x0a, 0x7e, 0x0f, 0x18,
        0x00, 0xf8, 0x02, 0x03, 0x04, 0x05, 0x00, 0x00, 0x81, 0xbf,
    ];
    let dwordx2 = [
        0x10, 0x0b, 0x24, 0xf4, 0x20, 0x00, 0x00, 0xfa, 0x7f, 0xc0, 0x8c, 0xbf, 0x2c, 0x02, 0x04,
        0x7e, 0x2d, 0x02, 0x06, 0x7e, 0x80, 0x02, 0x08, 0x7e, 0xf2, 0x02, 0x0a, 0x7e, 0x0f, 0x18,
        0x00, 0xf8, 0x02, 0x03, 0x04, 0x05, 0x00, 0x00, 0x81, 0xbf,
    ];

    let dword = compile_graphics(Gfx1030, CONSTANT_VS, &dword).expect("compile dword load");
    assert_eq!(dword.graphics_constant_buffer_bytes, [20, 0, 0, 0]);
    assert!(dword.ir.contains("load.cbv0.u32 byte 0x10"));

    let dwordx2 = compile_graphics(Gfx1030, CONSTANT_VS, &dwordx2).expect("compile dwordx2 load");
    assert_eq!(dwordx2.graphics_constant_buffer_bytes, [0, 40, 0, 0]);
    assert!(dwordx2.ir.contains("load.cbv1.u32 byte 0x20"));
    assert!(dwordx2.ir.contains("load.cbv1.u32 byte 0x24"));
}

fn graphics_verify_reason(error: &CompileError) -> &'static str {
    let CompileError::GraphicsStage { error, .. } = error else {
        panic!("expected a graphics stage error, got {error:?}")
    };
    let CompileError::Verify { reason, .. } = error.as_ref() else {
        panic!("expected a graphics verification error, got {error:?}")
    };
    reason
}

#[test]
fn compiles_s_load_constant_buffer_form() {
    let pixel = [
        0x12, 0x0b, 0x08, 0xf4, 0x30, 0x00, 0x00, 0xfa, 0x7f, 0xc0, 0x8c, 0xbf, 0x2c, 0x02, 0x04,
        0x7e, 0x2d, 0x02, 0x06, 0x7e, 0x2e, 0x02, 0x08, 0x7e, 0x2f, 0x02, 0x0a, 0x7e, 0x0f, 0x18,
        0x00, 0xf8, 0x02, 0x03, 0x04, 0x05, 0x00, 0x00, 0x81, 0xbf,
    ];

    let compiled = compile_graphics(Gfx1030, CONSTANT_VS, &pixel).expect("compile s_load fixture");
    assert_eq!(compiled.graphics_constant_buffer_bytes, [0, 0, 64, 0]);
    assert!(compiled.ir.contains("load.cbv2.u32 byte 0x30"));
    assert!(compiled.ir.contains("load.cbv2.u32 byte 0x3c"));
    assert!(compiled.disassembly.contains("s_load_dwordx4"));
}

#[test]
fn rejects_invalid_smem_constant_buffer_uses() {
    let valid = include_bytes!("../../../fixtures/rdna2/x9-cbv-ps.bin");

    let mut unaligned = valid.to_vec();
    unaligned[4] = 2;
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &unaligned).unwrap_err();
    assert!(
        graphics_verify_reason(&error).contains("aligned"),
        "{error:?}"
    );

    let mut out_of_bounds = valid.to_vec();
    out_of_bounds[4] = 0xfc;
    out_of_bounds[5] = 0x0f;
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &out_of_bounds).unwrap_err();
    assert!(
        graphics_verify_reason(&error).contains("4096-byte"),
        "{error:?}"
    );

    let mut wrong_resource = valid.to_vec();
    wrong_resource[0] &= 0xc0;
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &wrong_resource).unwrap_err();
    assert!(
        graphics_verify_reason(&error).contains("CBV ABI"),
        "{error:?}"
    );

    let mut descriptor_overwrite = valid.to_vec();
    let first = u32::from_le_bytes(descriptor_overwrite[..4].try_into().unwrap());
    let first = (first & !(0x7f << 6)) | (28 << 6);
    descriptor_overwrite[..4].copy_from_slice(&first.to_le_bytes());
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &descriptor_overwrite).unwrap_err();
    assert!(
        graphics_verify_reason(&error).contains("descriptor"),
        "{error:?}"
    );

    let mut missing_wait = valid.to_vec();
    missing_wait.drain(8..12);
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &missing_wait).unwrap_err();
    assert!(
        graphics_verify_reason(&error).contains("uninitialized"),
        "{error:?}"
    );
}

#[test]
fn compiles_mvp_constant_buffer_vertex_and_sampling_pixel_pipeline() {
    let vertex = include_bytes!("../../../fixtures/rdna2/x9-mvp-vs.bin");
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-sample-ps.bin");
    let compiled = compile_graphics(Gfx1030, vertex, pixel).expect("compile MVP texture pipeline");

    assert_eq!(compiled.graphics_constant_buffer_bytes, [64, 0, 0, 0]);
    assert!(
        compiled
            .msl
            .contains("constant uint* xenora_cbv0 [[buffer(2)]]"),
        "{}",
        compiled.msl
    );
    assert!(compiled.ir.contains("load.cbv0.u32 byte 0x3c"));
    assert!(compiled.ir.contains("sample_lz.2d.f32 tex0, samp0"));
}

#[test]
fn links_constant_and_varying_graphics_fixtures() {
    let constant = compile_graphics(Gfx1030, CONSTANT_VS, CONSTANT_PS).unwrap();
    assert!(
        constant
            .disassembly
            .contains("exp mrt0, v8, v9, v9, v8 done vm")
    );
    assert!(constant.ir.contains("export.f32x4 mrt0, t0, t1, t1, t0"));
    assert!(constant.msl.contains("fragment PixelOutput xenora_pixel()"));

    let varying = compile_graphics(Gfx1030, VARYING_VS, VARYING_PS).unwrap();
    assert!(varying.ir.contains("export.f32x4 param0, t4, t5, t6, t7"));
    assert!(varying.ir.contains("export.f32x4 mrt0, t0, t1, t2, t3"));
    assert!(
        varying
            .msl
            .contains("float4 parameter0 [[user(locn0), center_perspective]]")
    );
    for component in 0..4 {
        assert!(varying.ir.contains(&format!(
            "interpolate.center_perspective.f32 attr0[{component}]"
        )));
    }
}

#[test]
fn links_two_independent_parameter_exports_and_interpolation_slots() {
    let vertex = include_bytes!("../../../fixtures/rdna2/x9-multivarying-vs.bin");
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-multivarying-ps.bin");
    let compiled = compile_graphics(Gfx1030, vertex, pixel).expect("compile multivarying fixture");
    for index in 0..2 {
        assert!(
            compiled.msl.contains(&format!(
                "float4 parameter{index} [[user(locn{index}), center_perspective]]"
            )),
            "{}",
            compiled.msl
        );
        assert!(
            compiled.ir.contains(&format!("export.f32x4 param{index},")),
            "{}",
            compiled.ir
        );
    }
    for (attribute, component) in [(0, 0), (0, 1), (1, 2), (1, 3)] {
        assert!(
            compiled.ir.contains(&format!(
                "interpolate.center_perspective.f32 attr{attribute}[{component}]"
            )),
            "{}",
            compiled.ir
        );
        assert!(
            compiled
                .msl
                .contains(&format!("input.parameter{attribute}[{component}]")),
            "{}",
            compiled.msl
        );
    }
}

#[test]
fn exposes_stage_specific_bindings_and_four_color_depth_exports() {
    let vertex = include_bytes!("../../../fixtures/rdna2/x9-mrt-cbv-vs.bin");
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-mrt4-depth-ps.bin");
    let compiled = compile_graphics(Gfx1030, vertex, pixel).expect("compile MRT4/depth fixture");
    assert_eq!(compiled.graphics_color_count, 4);
    assert!(compiled.graphics_writes_depth);
    assert!(!compiled.graphics_uses_texture);
    assert_eq!(
        compiled.graphics_vertex_constant_buffer_bytes,
        [32, 48, 64, 80]
    );
    assert_eq!(
        compiled.graphics_fragment_constant_buffer_bytes,
        [16, 32, 48, 64]
    );
    assert_eq!(compiled.graphics_constant_buffer_bytes, [32, 48, 64, 80]);
    let (vertex_msl, pixel_msl) = compiled.msl.split_once("struct PixelOutput").unwrap();
    for slot in 0..4 {
        assert!(vertex_msl.contains(&format!(
            "constant uint* xenora_cbv{slot} [[buffer({})]]",
            slot + 2
        )));
        assert!(pixel_msl.contains(&format!(
            "constant uint* xenora_cbv{slot} [[buffer({slot})]]"
        )));
        assert!(pixel_msl.contains(&format!("float4 color{slot} [[color({slot})]]")));
        assert!(compiled.ir.contains(&format!("export.f32x4 mrt{slot},")));
    }
    assert!(pixel_msl.contains("float depth [[depth(any)]]"));
    assert!(compiled.ir.contains("export.f32 mrtz"));

    // Remove the second export, leaving MRT0, MRT2, MRT3 and MRTZ.
    let mut sparse = pixel.to_vec();
    sparse.drain(0x78..0x80);
    assert!(matches!(
        compile_graphics(Gfx1030, vertex, &sparse),
        Err(CompileError::GraphicsLink {
            reason: "pixel MRT exports must be contiguous from MRT0"
        })
    ));

    // Retarget the second export to MRT0, creating a duplicate color export.
    let mut duplicate = pixel.to_vec();
    duplicate[0x78] = 0x0f;
    let error = compile_graphics(Gfx1030, vertex, &duplicate).unwrap_err();
    assert_eq!(
        graphics_verify_reason(&error),
        "export target is written more than once"
    );

    // MRT3 must not terminate the shader if a subsequent MRTZ exists.
    let mut early_done = pixel.to_vec();
    early_done[0x89] |= 0x08;
    assert!(matches!(
        compile_graphics(Gfx1030, vertex, &early_done),
        Err(CompileError::GraphicsLink {
            reason: "pixel DONE must be set only on the final MRT or MRTZ export"
        })
    ));
}

#[test]
fn preserves_sampling_and_independent_stage_constant_buffer_extents_for_mrt() {
    let vertex = include_bytes!("../../../fixtures/rdna2/x9-mvp-vs.bin");
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-mrt-sample-ps.bin");
    let compiled = compile_graphics(Gfx1030, vertex, pixel).expect("compile sampled MRT fixture");
    assert_eq!(compiled.graphics_color_count, 2);
    assert!(compiled.graphics_uses_texture);
    assert!(!compiled.graphics_writes_depth);
    assert_eq!(
        compiled.graphics_vertex_constant_buffer_bytes,
        [64, 0, 0, 0]
    );
    assert_eq!(
        compiled.graphics_fragment_constant_buffer_bytes,
        [0, 32, 0, 0]
    );
    assert_eq!(compiled.graphics_constant_buffer_bytes, [64, 32, 0, 0]);
    assert!(compiled.ir.contains("sample_lz.2d.f32 tex0, samp0"));
    assert!(compiled.disassembly.contains("s_waitcnt vmcnt(0)"));
    assert!(compiled.ir.contains("load.cbv1.u32 byte 0x1c"));
    assert!(compiled.msl.contains("tex0.sample(samp0, float2("));
    assert!(compiled.msl.contains("float4 color0 [[color(0)]]"));
    assert!(compiled.msl.contains("float4 color1 [[color(1)]]"));
    assert!(!compiled.msl.contains("float4 color2 [[color(2)]]"));

    // A vector wait without a preceding image sample is outside the
    // supported graphics contract.
    let mut early_wait = pixel.to_vec();
    let wait = early_wait.drain(36..40).collect::<Vec<_>>();
    early_wait.splice(0..0, wait);
    let error = compile_graphics(Gfx1030, vertex, &early_wait).unwrap_err();
    assert_eq!(
        graphics_verify_reason(&error),
        "instruction is unsupported at this point in the graphics stage"
    );
}

#[test]
fn compute_has_no_graphics_metadata() {
    let code = include_bytes!("../../../fixtures/rdna2/add.bin");
    let compiled = compile(Gfx1030, code).unwrap();
    assert!(compiled.compute_output.is_some());
    assert_eq!(compiled.graphics_color_count, 0);
    assert!(!compiled.graphics_uses_texture);
    assert!(!compiled.graphics_writes_depth);
    assert_eq!(compiled.graphics_vertex_constant_buffer_bytes, [0; 4]);
    assert_eq!(compiled.graphics_fragment_constant_buffer_bytes, [0; 4]);
    assert_eq!(compiled.graphics_constant_buffer_bytes, [0; 4]);
}

#[test]
fn links_contiguous_mrt0_to_mrt2_exports_and_requires_final_done() {
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-mrt-ps.bin");
    let compiled = compile_graphics(Gfx1030, CONSTANT_VS, pixel).expect("compile MRT fixture");
    for index in 0..3 {
        assert!(
            compiled
                .msl
                .contains(&format!("float4 color{index} [[color({index})]]")),
            "{}",
            compiled.msl
        );
        assert!(
            compiled.ir.contains(&format!("export.f32x4 mrt{index},")),
            "{}",
            compiled.ir
        );
    }
    assert!(
        !compiled.msl.contains("color3 [[color(3)]]"),
        "{}",
        compiled.msl
    );

    let mut early_done = pixel.to_vec();
    early_done[9] |= 0x08; // Set DONE on the first, non-final MRT export.
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &early_done).unwrap_err();
    assert!(error.to_string().contains("DONE"), "{error}");

    let mut missing_done = pixel.to_vec();
    missing_done[25] &= !0x08; // Clear DONE on the final MRT export.
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &missing_done).unwrap_err();
    assert!(error.to_string().contains("DONE"), "{error}");
}

#[test]
fn links_depth_export_and_requires_final_done() {
    let pixel = include_bytes!("../../../fixtures/rdna2/x9-depth-ps.bin");
    let compiled = compile_graphics(Gfx1030, CONSTANT_VS, pixel).expect("compile depth fixture");
    assert!(
        compiled.msl.contains("float depth [[depth(any)]]"),
        "{}",
        compiled.msl
    );
    assert!(compiled.ir.contains("export.f32 mrtz"), "{}", compiled.ir);
    assert!(compiled.msl.contains("output.depth ="), "{}", compiled.msl);

    let mut early_done = pixel.to_vec();
    early_done[13] |= 0x08;
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &early_done).unwrap_err();
    assert!(error.to_string().contains("DONE"), "{error}");

    let mut missing_done = pixel.to_vec();
    missing_done[21] &= !0x08;
    let error = compile_graphics(Gfx1030, CONSTANT_VS, &missing_done).unwrap_err();
    assert!(error.to_string().contains("DONE"), "{error}");
}

#[test]
fn compiles_vop3_unary_graphics_and_refuses_reserved_pixel_registers() {
    let fixture = include_bytes!("../../../fixtures/rdna2/x9-vop3-unary-ps.bin");
    let shader = compile_graphics(Gfx1030, VARYING_VS, fixture).unwrap();
    assert!(shader.disassembly.contains("v_ceil_f32_e64 v12, v8"));
    assert!(shader.disassembly.contains("v_rndne_f32_e64 v13, v8"));

    let mut reserved_dst = fixture.to_vec();
    reserved_dst[16] = 0; // VOP3 VDST, replace v12 with interpolation input v0.
    let error = compile_graphics(Gfx1030, VARYING_VS, &reserved_dst).unwrap_err();
    assert_stage_error(&error, "pixel", 16, "pixel VGPRs 0 and 1 are reserved");

    let mut reserved_src = fixture.to_vec();
    reserved_src[20] = 0; // Low byte of VOP3 SRC0, replace v8 with v0.
    let error = compile_graphics(Gfx1030, VARYING_VS, &reserved_src).unwrap_err();
    assert_stage_error(
        &error,
        "pixel",
        16,
        "source VGPR is uninitialized or reserved",
    );
}

#[test]
fn preserves_transform_operands_and_keeps_vertex_arithmetic_unfused() {
    let shader = compile_graphics(Gfx1030, TRANSFORM_VS, CONSTANT_PS).unwrap();
    assert!(shader.ir.contains("0010: t10 = mul.f32 t0, t8"));
    assert!(shader.ir.contains("0014: t11 = mul.f32 t1, t8"));
    assert!(shader.ir.contains("0018: t12 = add.f32 t10, t9"));
    assert!(
        shader
            .ir
            .contains("001c: export.f32x4 pos0, t12, t11, t2, t3")
    );
    assert!(
        shader
            .msl
            .contains("    #pragma clang fp contract(off)\n    #pragma clang fp reassociate(off)")
    );
}

#[test]
fn refuses_unlinked_or_missing_exports() {
    for (vertex, pixel, expected) in [
        (VARYING_VS, CONSTANT_PS, "PARAM0"),
        (CONSTANT_VS, VARYING_PS, "PARAM0"),
        (END, CONSTANT_PS, "POS0"),
        (CONSTANT_VS, END, "MRT0"),
    ] {
        let error = compile_graphics(Gfx1030, vertex, pixel).unwrap_err();
        assert!(matches!(error, CompileError::GraphicsLink { .. }));
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn refuses_invalid_export_sources_stage_and_placement() {
    let mut uninitialized = CONSTANT_VS.to_vec();
    uninitialized[4] = 8;
    let mut duplicate = CONSTANT_VS[..8].to_vec();
    duplicate.extend_from_slice(CONSTANT_VS);
    let mut trailing = CONSTANT_VS.to_vec();
    trailing.extend_from_slice(END);
    let mut misplaced_move = CONSTANT_VS[..8].to_vec();
    misplaced_move.extend_from_slice(&CONSTANT_PS[..4]);
    misplaced_move.extend_from_slice(END);
    for (vertex, expected_offset, message) in [
        (
            &uninitialized[..],
            0,
            "source VGPR is uninitialized or reserved",
        ),
        (&duplicate[..], 8, "export target is written more than once"),
        (&trailing[..], 12, "instruction follows program termination"),
        (&misplaced_move[..], 8, "instruction is unsupported"),
        (&CONSTANT_VS[..8], 8, "missing program termination"),
        (CONSTANT_PS, 8, "export target is invalid for this stage"),
    ] {
        let error = compile_graphics(Gfx1030, vertex, CONSTANT_PS).unwrap_err();
        assert_stage_error(&error, "vertex", expected_offset, message);
    }
}

#[test]
fn refuses_unsupported_interpolation_and_graphics_resources() {
    for (index, replacement, expected_offset, expected) in [
        (0, 1, 0, "instruction is unsupported"),
        (1, 0x20, 0, "instruction is unsupported"),
        (4, 2, 4, "matching second interpolation phase"),
        (5, 1, 4, "matching second interpolation phase"),
        (6, 0x25, 4, "matching second interpolation phase"),
    ] {
        let mut pixel = VARYING_PS.to_vec();
        pixel[index] = replacement;
        let error = compile_graphics(Gfx1030, VARYING_VS, &pixel).unwrap_err();
        assert_stage_error(&error, "pixel", expected_offset, expected);
    }
    let resource_instruction = &include_bytes!("../../../fixtures/rdna2/add.bin")[..8];
    let error = compile_graphics(Gfx1030, resource_instruction, CONSTANT_PS).unwrap_err();
    assert_stage_error(&error, "vertex", 0, "instruction is unsupported");
    let error = compile(Gfx1030, CONSTANT_VS).unwrap_err();
    assert!(matches!(error, CompileError::Verify { offset: 0, .. }));
}

fn assert_stage_error(error: &CompileError, stage: &str, offset: usize, message: &str) {
    let CompileError::GraphicsStage {
        stage: actual_stage,
        error: cause,
    } = error
    else {
        panic!("expected stage-specific error, found {error}");
    };
    assert_eq!(*actual_stage, stage);
    assert!(
        matches!(cause.as_ref(), CompileError::Verify { offset: actual, reason } if *actual == offset && reason.contains(message)),
        "{error}"
    );
}
