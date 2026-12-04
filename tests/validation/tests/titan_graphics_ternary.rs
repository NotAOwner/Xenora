// SPDX-License-Identifier: GPL-3.0-or-later

//! The independently derived literal witnesses are embedded in both stage fixtures.
use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};

const VS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-ternary-fixtures/ternary-vs.bin");
const PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-ternary-fixtures/ternary-ps.bin");
const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn integer_ternary_graphics_match_literal_known_answers_on_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().unwrap();
    for (stage, vertex, pixel) in [("vertex", VS, VARYING_PS), ("pixel", VARYING_VS, PS)] {
        let shader = compile_graphics(Gfx1030, vertex, pixel).unwrap();
        for (input, expected) in [(0.25, [0, 255, 0, 255]), (0.5, [255, 255, 0, 255])] {
            // Both the correct input and deliberate mismatch use actual vertex data.
            let pixels = gpu
                .render_rgba8(
                    &shader.msl,
                    [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT],
                    &POSITIONS,
                    &[[input, 0.0, 0.0, 1.0]; 3],
                    [4, 4],
                    [19, 43, 93, 251],
                )
                .unwrap();
            assert_eq!(pixels, expected.repeat(16), "stage={stage}, input={input}");
        }
    }
}
