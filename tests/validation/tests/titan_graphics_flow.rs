// SPDX-License-Identifier: GPL-3.0-or-later

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};

const VARYING_VS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-vs.bin");
const VARYING_PS: &[u8] = include_bytes!("../../../fixtures/rdna2/x9-varying-ps.bin");
const LOOP_VS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-flow-fixtures/loop-vs.bin");
const LOOP_PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-flow-fixtures/loop-ps.bin");
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];

fn fixture(code: &[u8], trips: u32, expected: u32) -> Vec<u8> {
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
        result[4 * index..4 * index + 4].copy_from_slice(&replacement.to_le_bytes());
    }
    result
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn static_scalar_loops_and_forward_edges_match_exact_native_pixels() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let mut renders = 0;
    // Independent known answers: n iterations each add 3, final counter is
    // zero, the final SCC is true, and the skipped assignment leaves 5.
    for (stage, base) in [("vertex", LOOP_VS), ("pixel", LOOP_PS)] {
        for (trips, sum, expected, input, answer) in [
            (0, 0, 0, 0.25, [0, 255, 0, 255]),
            (0, 0, 0, 0.5, [255, 255, 0, 255]),
            (1, 3, 3, 0.25, [0, 255, 0, 255]),
            (1, 3, 3, 0.5, [255, 255, 0, 255]),
            (3, 9, 9, 0.25, [0, 255, 0, 255]),
            (3, 9, 9, 0.5, [255, 255, 0, 255]),
            (7, 21, 21, 0.25, [0, 255, 0, 255]),
            (7, 21, 21, 0.5, [255, 255, 0, 255]),
            (3, 9, 10, 0.25, [255, 255, 0, 255]),
        ] {
            let code = fixture(base, trips, expected);
            let (vertex, pixel) = if stage == "vertex" {
                (code.as_slice(), VARYING_PS)
            } else {
                (VARYING_VS, code.as_slice())
            };
            let shader = compile_graphics(Gfx1030, vertex, pixel).unwrap();
            let actual = gpu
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
                actual,
                answer.repeat(16),
                "{stage} trips={trips} actual sum={sum} expected={expected} input={input}"
            );
            renders += 1;
        }
    }
    eprintln!(
        "{renders} native renders, {} exact RGBA8 pixels on {}",
        renders * 16,
        gpu.device_name()
    );
}
