// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent literal dword expectations are in the original assembly witness.
use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};

const VS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-graphics-binary-fixtures/titan-graphics-binary-vs.bin"
);
const PS: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-graphics-binary-fixtures/titan-graphics-binary-ps.bin"
);
const CONSTANT_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-constant-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];
const CLEAR: [u8; 4] = [19, 43, 93, 251];

#[test]
#[ignore = "requires native Metal device"]
fn integer_vop3_graphics_known_answers_on_metal() {
    let gpu = NativeCompute::new().expect("native Metal device");
    let draw = |vertex: &[u8], pixel: &[u8], bits: u32, expected: [u8; 4]| {
        let shader = compile_graphics(Gfx1030, vertex, pixel).expect("compile graphics");
        let actual = gpu
            .render_rgba8(
                &shader.msl,
                [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT],
                &POSITIONS,
                &[[f32::from_bits(bits), 0.0, 0.0, 1.0]; 3],
                [4, 4],
                CLEAR,
            )
            .expect("draw translated graphics");
        assert_eq!(actual, expected.repeat(16));
    };
    draw(CONSTANT_VS, PS, 0, [0, 255, 0, 255]);
    draw(VS, VARYING_PS, 0x1234_5678, [0, 255, 0, 255]);

    // A changed dynamic operand must make the vertex-stage self-check fail.
    draw(VS, VARYING_PS, 0x1234_5679, [255, 255, 0, 255]);
    // A changed literal expected result must make the pixel self-check fail.
    let mut wrong = PS.to_vec();
    assert_eq!(&wrong[0x54..0x58], &[0x82, 0x02, 0x2a, 0x7e]);
    wrong[0x54] = 0x83;
    draw(CONSTANT_VS, &wrong, 0, [255, 255, 0, 255]);
}
