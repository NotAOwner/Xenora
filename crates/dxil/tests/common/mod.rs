// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(dead_code)]

use xenora_dxil::{
    dxil::Module,
    interp::{Bindings, Texture2D},
    parse_dxbc,
};

pub const COMPUTE: &[u8] = include_bytes!("../../../../fixtures/dxil/compute.dxil");
pub const VERTEX: &[u8] = include_bytes!("../../../../fixtures/dxil/vertex.dxil");
pub const PIXEL: &[u8] = include_bytes!("../../../../fixtures/dxil/pixel.dxil");
pub const STRUCTURED: &[u8] = include_bytes!("../../../../fixtures/dxil/structured.dxil");
pub const STRUCTURED_LEGACY: &[u8] =
    include_bytes!("../../../../fixtures/dxil/structured-legacy.dxil");
pub const SAMPLED_PIXEL: &[u8] = include_bytes!("../../../../fixtures/dxil/sampled-pixel.dxil");
pub const IMAGE_STORE: &[u8] = include_bytes!("../../../../fixtures/dxil/image-store.dxil");
pub const WAVE_OPS: &[u8] = include_bytes!("../../../../fixtures/dxil/wave-ops.dxil");
pub const SCALAR_CAST: &[u8] = include_bytes!("../../../../fixtures/dxil/scalar-cast.dxil");

pub const GROUPS: [u32; 3] = [2, 1, 1];
pub const WAVE_SIZE: u32 = 32;
pub const BIAS: u32 = 17;
pub const WORDS: u32 = GROUPS[0] * WAVE_SIZE;

pub const POSITIONS: [[f32; 4]; 3] = [
    [-1.0, -1.0, 0.0, 1.0],
    [3.0, -1.0, 0.0, 1.0],
    [-1.0, 3.0, 0.0, 1.0],
];
pub const COLOR: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
pub const EXTENT: [usize; 2] = [8, 8];
pub const CLEAR: [u8; 4] = [19, 37, 73, 255];

pub fn module(bytes: &[u8]) -> Module {
    parse_dxbc(bytes).expect("original synthetic DXIL module")
}

pub fn input_words() -> Vec<u32> {
    // A legacy BufferLoad produces four words even when only the first
    // is extracted. The final lane still needs its three trailing words.
    (0..WORDS + 3).map(|i| 5 * i + 3).collect()
}

pub fn compute_bindings() -> Bindings {
    Bindings {
        cbv: vec![vec![BIAS, 0, 0, 0]],
        srv: vec![input_words()],
        uav: vec![vec![0; WORDS as usize]],
        ..Default::default()
    }
}

pub fn graphics_bindings() -> Bindings {
    Bindings {
        cbv: vec![COLOR.map(f32::to_bits).to_vec()],
        srv: Vec::new(),
        uav: Vec::new(),
        ..Default::default()
    }
}

pub fn expected_words() -> Vec<u32> {
    // All 32 lanes write their lane index to TGSM, and the mirrored load
    // permutes 0..31. Therefore the wave sum is (31*32)/2, lane zero
    // returns 31, and the loop adds one twice. The two groups are independent.
    (0..WORDS)
        .map(|i| 5 * i + 3 + BIAS + (31 * 32 / 2) + 31 + 2)
        .collect()
}

pub fn expected_pixels() -> Vec<u8> {
    // Clip-space triangle covers every 8-by-8 pixel center. Discard x>4
    // leaves columns 4..7 at the clear color. The interpolated constant
    // (0,1,0,1) dotted with (0,1,0) yields red=1, hence opaque yellow.
    let mut pixels = Vec::new();
    for _y in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            pixels.extend(if x < 4 { [255, 255, 0, 255] } else { CLEAR });
        }
    }
    pixels
}

pub const STRUCTURED_SENTINEL: u32 = 0xdead_beef;

pub fn structured_input() -> Vec<u32> {
    (0..WORDS)
        .flat_map(|id| [42, id + 1, 3 * id + 7, 99])
        .collect()
}

pub fn structured_bindings() -> Bindings {
    Bindings {
        srv: vec![structured_input()],
        uav: vec![vec![STRUCTURED_SENTINEL; WORDS as usize * 4]],
        ..Default::default()
    }
}

pub fn expected_structured_words() -> Vec<u32> {
    // Each 16-byte element has four words. The masked read starts at byte 4
    // and returns (id+1,3*id+7). The write stores their sum and the first word
    // at the same offset. Bytes at offsets 0 and 12 retain their sentinel.
    (0..WORDS)
        .flat_map(|id| [STRUCTURED_SENTINEL, 4 * id + 8, id + 1, STRUCTURED_SENTINEL])
        .collect()
}

pub fn sample_texture() -> Texture2D {
    Texture2D {
        width: 2,
        height: 2,
        rgba8: vec![
            0, 0, 0, 255, 255, 255, 0, 255, 255, 0, 255, 255, 0, 0, 0, 255,
        ],
    }
}

pub fn expected_sampled_pixels() -> Vec<u8> {
    // Implicit sample covers the four source texels in quadrants. The
    // explicit LOD sample supplies green from (1,0); integer texture load
    // supplies blue from (0,1). Both are 255. Red is 255 only in opposite
    // top-right and bottom-left quadrants; alpha is always opaque.
    let mut pixels = Vec::new();
    for y in 0..EXTENT[1] {
        for x in 0..EXTENT[0] {
            let red = if (x < 4) != (y < 4) { 255 } else { 0 };
            pixels.extend([red, 255, 255, 255]);
        }
    }
    pixels
}

pub fn store_texture() -> Texture2D {
    Texture2D {
        width: 8,
        height: 8,
        rgba8: CLEAR.repeat(64),
    }
}

pub fn image_store_bindings() -> Bindings {
    Bindings {
        texture: Some(store_texture()),
        ..Default::default()
    }
}

pub fn expected_image_store() -> Vec<u8> {
    // Lanes 0..31 have x=lane%8 and y=lane/8. Every texel of the first
    // four rows is written once with opaque cyan, and the others stay clear.
    [[0, 255, 255, 255].repeat(32), CLEAR.repeat(32)].concat()
}

pub fn wave_ops_bindings() -> Bindings {
    Bindings {
        uav: vec![vec![0; WORDS as usize * 4]],
        ..Default::default()
    }
}

pub fn expected_wave_ops() -> Vec<u32> {
    // Two 32-lane waves share one group. Only lane zero of each wave is first.
    // All lanes satisfy
    // lane<32 and exactly one satisfies lane==31. All(lane==31) and
    // Any(lane==32) are false. The packed predicate word has count in byte 1,
    // All in byte 2 and Any in byte 3.
    // AND(32..63)=32; OR(32..63)=63; XOR(first)=1. Product(first+1)=2;
    // min(32..63)=32, max(32..63)=63. The swap loop changes (3,7) to (7,3).
    (0..WORDS)
        .flat_map(|id| {
            [
                u32::from(id.is_multiple_of(WAVE_SIZE)) | (32 << 8) | (1 << 16) | (1 << 24),
                32 | (63 << 8) | (1 << 16),
                2 | (32 << 8) | (63 << 16),
                73,
            ]
        })
        .collect()
}

pub fn cast_bindings(value: f32, numerator: i32, denominator: i32) -> Bindings {
    Bindings {
        srv: vec![
            [value.to_bits(), numerator as u32, denominator as u32, 0].repeat(WAVE_SIZE as usize),
        ],
        uav: vec![vec![STRUCTURED_SENTINEL; WAVE_SIZE as usize * 4]],
        ..Default::default()
    }
}

pub fn expected_legacy_structured_words() -> Vec<u32> {
    // All four input words participate: 42 + (id+1) + (3id+7) + 99.
    // Legacy Store writes the sum and last input at byte offsets 0 and 4;
    // the final two words retain their original sentinel.
    (0..WORDS)
        .flat_map(|id| [4 * id + 149, 99, STRUCTURED_SENTINEL, STRUCTURED_SENTINEL])
        .collect()
}
