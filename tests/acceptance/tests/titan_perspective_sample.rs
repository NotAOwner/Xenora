// SPDX-License-Identifier: GPL-3.0-or-later

//! Original translated vertex/pixel texture witness with unequal clip W.
use xenora_metal::{
    MetalRgba8Texture, MetalRgba8TextureDesc, MetalSampler, NativeCompute, Rgba8MipLevel,
};
use xenora_shader::{
    Architecture::Gfx1030, PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT, compile_graphics,
};
use xenora_texture::{AddressMode, SamplerDesc};

const VS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-perspective-sample-fixtures/perspective-vs.bin");
const PS: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-perspective-sample-fixtures/perspective-ps.bin");
const COLORS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.0, 0.125],
    [5.0, -0.25, 10.0, 0.375],
    [-0.25, 6.0, 8.0, 0.875],
];
const CLIP_W: [[i32; 3]; 2] = [[1, 2, 4], [2, 4, 1]];
const ENTRIES: [&str; 2] = [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT];
const EXTENT: [usize; 2] = [4, 4];

#[derive(Clone, Copy)]
struct SamplerCase {
    modes: [AddressMode; 2],
    max_lod: i32,
}

const CASES: [SamplerCase; 3] = [
    SamplerCase {
        modes: [AddressMode::ClampToEdge, AddressMode::ClampToEdge],
        max_lod: 2,
    },
    SamplerCase {
        modes: [AddressMode::Wrap, AddressMode::Mirror],
        max_lod: 1,
    },
    SamplerCase {
        modes: [AddressMode::Mirror, AddressMode::Wrap],
        max_lod: 0,
    },
];

// Independently derived by two reviewers from the original stage listings,
// exact pixel-center weights and the point sampler contract. Row-major IDs.
const KNOWN_IDS: [[[u8; 16]; 3]; 2] = [
    [
        [32, 64, 64, 64, 32, 32, 64, 64, 0, 32, 32, 64, 0, 32, 32, 64],
        [
            32, 32, 37, 36, 32, 33, 33, 33, 9, 33, 32, 32, 12, 37, 36, 37,
        ],
        [2, 4, 11, 0, 14, 12, 2, 5, 6, 8, 9, 15, 3, 1, 4, 7],
    ],
    [
        [
            64, 64, 64, 64, 64, 64, 64, 64, 36, 64, 64, 64, 32, 32, 32, 64,
        ],
        [
            37, 33, 32, 33, 33, 37, 36, 37, 36, 37, 32, 33, 32, 33, 32, 33,
        ],
        [5, 8, 12, 2, 5, 8, 12, 2, 6, 4, 8, 14, 14, 13, 0, 2],
    ],
];

const KNOWN_ALPHA: [[u8; 16]; 2] = [
    [
        68, 78, 92, 109, 55, 63, 73, 85, 45, 51, 59, 68, 37, 42, 48, 55,
    ],
    [
        152, 161, 170, 181, 127, 135, 144, 154, 96, 103, 111, 120, 57, 63, 69, 77,
    ],
];

fn positions(w: [i32; 3]) -> [[f32; 4]; 3] {
    let projected = [[-1.0, -1.0], [3.0, -1.0], [-1.0, 3.0]];
    std::array::from_fn(|i| {
        let w = w[i] as f32;
        [projected[i][0] * w, projected[i][1] * w, 0.0, w]
    })
}

// Each texture level, texel and RGBA channel has a distinguishable byte.
fn texel(id: u8) -> [u8; 4] {
    [11 + id, 70 + id, 130 + id, 190 + id]
}

fn mip_bytes(level: u8) -> Vec<u8> {
    let size = 4 >> level;
    (0..size)
        .flat_map(|y| (0..size).flat_map(move |x| texel(32 * level + 4 * y + x)))
        .collect()
}

fn texel_index(numerator: i32, denominator: i32, size: i32, mode: AddressMode) -> i32 {
    let scaled = numerator * size;
    // The selected cases stay strictly inside a texel's interval.
    assert_ne!(scaled.rem_euclid(denominator), 0);
    let index = scaled.div_euclid(denominator);
    match mode {
        AddressMode::ClampToEdge => index.clamp(0, size - 1),
        AddressMode::Wrap => index.rem_euclid(size),
        AddressMode::Mirror => {
            let reflected = index.rem_euclid(2 * size);
            reflected.min(2 * size - 1 - reflected)
        }
        _ => unreachable!("only the three selected sampler modes are used"),
    }
}

// Projected triangle spans eight pixels from the bottom-left. For each
// center, affine weights are (16-b-c,b,c)/16 with b=2*x+1, c=7-2*y.
// Divide each weight by its clip W, then normalize. Integers with a common
// denominator of 64 give exact rational U,V and LOD; the vertex computes Z/2.
fn expected_samples(w: [i32; 3], case: SamplerCase) -> Vec<(u8, u8)> {
    (0..4)
        .flat_map(|y| {
            (0..4).map(move |x| {
                let b = 2 * x + 1;
                let c = 7 - 2 * y;
                let weights = [4 * (16 - b - c) / w[0], 4 * b / w[1], 4 * c / w[2]];
                let denominator: i32 = weights.iter().sum();
                let weighted =
                    |values: [i32; 3]| weights.iter().zip(values).map(|(a, v)| a * v).sum::<i32>();
                let u = weighted([-4, 20, -1]); // quarter units
                let v = weighted([-4, -1, 24]);
                let lod = weighted([0, 5, 4]);
                // Nearest mip selection, clamped to the sampler's integer LOD range.
                assert_ne!((2 * lod + denominator) % (2 * denominator), 0);
                let mip = ((2 * lod + denominator) / (2 * denominator)).min(case.max_lod);
                let size = 4 >> mip;
                let tx = texel_index(u, 4 * denominator, size, case.modes[0]);
                let ty = texel_index(v, 4 * denominator, size, case.modes[1]);
                let id = (32 * mip + 4 * ty + tx) as u8;
                // PARAM1.x is the separately interpolated alpha. Convert its
                // exact rational value to UNORM8 with nearest rounding.
                let alpha = 255 * weighted([1, 3, 7]);
                let alpha_denominator = 8 * denominator;
                assert_ne!((2 * alpha + alpha_denominator) % (2 * alpha_denominator), 0);
                let alpha_byte = ((2 * alpha + alpha_denominator) / (2 * alpha_denominator)) as u8;
                (id, alpha_byte)
            })
        })
        .collect()
}

fn expected_pixels(ids: &[u8], alphas: &[u8]) -> Vec<u8> {
    ids.iter()
        .zip(alphas)
        .flat_map(|(&id, &alpha)| {
            let [red, _, blue, texture_alpha] = texel(id);
            [red, blue, texture_alpha, alpha]
        })
        .collect()
}

#[test]
fn perspective_sample_links_both_parameter_slots() {
    let shader = compile_graphics(Gfx1030, VS, PS).expect("translate original fixture pair");
    assert_eq!(shader.compute_output, None);
    assert_eq!(shader.msl.matches(".sample(").count(), 1);
    for (attr, component) in [(0, 0), (0, 1), (1, 2), (1, 0)] {
        assert!(shader.ir.contains(&format!(
            "interpolate.center_perspective.f32 attr{attr}[{component}]"
        )));
    }
    for (geometry, w) in CLIP_W.into_iter().enumerate() {
        for (sampler, case) in CASES.into_iter().enumerate() {
            let known: Vec<_> = KNOWN_IDS[geometry][sampler]
                .into_iter()
                .zip(KNOWN_ALPHA[geometry])
                .collect();
            assert_eq!(expected_samples(w, case), known);
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn perspective_sample_matches_exact_native_pixels() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let shader = compile_graphics(Gfx1030, VS, PS).unwrap();
    let gpu = NativeCompute::new().expect("native Metal device");
    let mips = [mip_bytes(0), mip_bytes(1), mip_bytes(2)];
    let levels = [
        Rgba8MipLevel::new_packed(0, 4, 4, &mips[0]),
        Rgba8MipLevel::new_packed(1, 2, 2, &mips[1]),
        Rgba8MipLevel::new_packed(2, 1, 1, &mips[2]),
    ];
    let texture = MetalRgba8Texture::upload(
        gpu.device(),
        MetalRgba8TextureDesc::new(4, 4, 3).unwrap(),
        &levels,
    )
    .unwrap();
    for (geometry, w) in CLIP_W.into_iter().enumerate() {
        for (sampler_index, case) in CASES.into_iter().enumerate() {
            let desc = SamplerDesc {
                address_u: case.modes[0],
                address_v: case.modes[1],
                max_lod: case.max_lod as f32,
                ..SamplerDesc::nearest_clamp()
            };
            let sampler = MetalSampler::new(gpu.device(), desc).unwrap();
            let pixels = gpu
                .render_rgba8_sampled(
                    &shader.msl,
                    ENTRIES,
                    &positions(w),
                    &COLORS,
                    EXTENT,
                    [0; 4],
                    Some((&texture, &sampler)),
                )
                .unwrap();
            assert_eq!(
                pixels,
                expected_pixels(&KNOWN_IDS[geometry][sampler_index], &KNOWN_ALPHA[geometry]),
                "W={w:?}, {desc:?}"
            );
        }
    }
}
