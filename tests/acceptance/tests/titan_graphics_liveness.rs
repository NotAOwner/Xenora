// SPDX-License-Identifier: GPL-3.0-or-later

//! Original native known answers for live exports and a retained sample binding.
use xenora_metal::{
    MetalRgba8Texture, MetalRgba8TextureDesc, MetalSampler, NativeCompute, Rgba8MipLevel,
};
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};
use xenora_texture::SamplerDesc;

const VS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-liveness-fixtures/live-vs.bin");
const PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-liveness-fixtures/live-ps.bin");
const SAMPLE_PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-graphics-liveness-fixtures/dead-sample-ps.bin");
const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.5, 1.0],
    [3.0, -1.0, 0.5, 1.0],
    [-1.0, 3.0, 0.5, 1.0],
];
const ENTRIES: [&str; 2] = [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT];
const CLEAR: [u8; 4] = [19, 43, 93, 251];

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn liveness_preserves_all_native_exports_and_sample_binding() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().unwrap();
    let mrt = compile_graphics(Gfx1030, VS, PS).unwrap();
    let sampled = compile_graphics(Gfx1030, VS, SAMPLE_PS).unwrap();
    let texture = MetalRgba8Texture::upload(
        gpu.device(),
        MetalRgba8TextureDesc::new(1, 1, 1).unwrap(),
        &[Rgba8MipLevel::new_packed(0, 1, 1, &[91, 137, 17, 53])],
    )
    .unwrap();
    let sampler = MetalSampler::new(gpu.device(), SamplerDesc::nearest_clamp()).unwrap();
    // Vertex halves the red input. The live pixel XOR toggles 0x00800000,
    // mapping .25 to .125 and .125 to .25; MRT1 independently exports red.
    // The sampled fixture exports the original varying, not the sample.
    for (input, mrt_red, sample_red) in [(0.5, 32, 64), (0.25, 64, 32)] {
        let colors = [[input, 0.25, 0.75, 1.0]; 3];
        let pixels = gpu
            .render_rgba8_mrt(&mrt.msl, ENTRIES, &POSITIONS, &colors, [4, 4], CLEAR, 2)
            .unwrap();
        assert_eq!(
            pixels,
            vec![
                [mrt_red, 64, 191, 255].repeat(16),
                [255, 0, 0, 255].repeat(16)
            ]
        );
        let pixels = gpu
            .render_rgba8_sampled(
                &sampled.msl,
                ENTRIES,
                &POSITIONS,
                &colors,
                [4, 4],
                CLEAR,
                Some((&texture, &sampler)),
            )
            .unwrap();
        assert_eq!(pixels, [sample_red, 64, 191, 255].repeat(16));
    }
}
