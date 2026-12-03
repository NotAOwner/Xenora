// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};

const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];

macro_rules! stages {
    ($family:literal) => {
        (
            $family,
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
#[ignore = "requires native Metal with API and shader validation"]
fn known_scalar_results_and_scc_match_exact_literal_checks_on_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    for (family, vs, ps) in [
        stages!("unary"),
        stages!("arithmetic"),
        stages!("logic"),
        stages!("wide"),
        stages!("immediate"),
        stages!("vector"),
    ] {
        for (stage, vertex, pixel) in [("vertex", vs, VARYING_PS), ("pixel", VARYING_VS, ps)] {
            let shader = compile_graphics(Gfx1030, vertex, pixel).unwrap();
            for (input, expected) in [(0.25, [0, 255, 0, 255]), (0.5, [255, 255, 0, 255])] {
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
                assert_eq!(
                    pixels,
                    expected.repeat(16),
                    "{family} {stage}, input={input}"
                );
            }
        }
    }
}
