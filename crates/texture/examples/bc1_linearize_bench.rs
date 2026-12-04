// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded, correctness-gated CPU benchmark for BC1 linearization.
//!
//! The gate first re-derives the 2x2-block tile layout independently of
//! `TiledBc1` (the layout is documented as row-major 2x2 tiles of BC1
//! blocks) and checks sampled blocks of a deterministic payload, then checks
//! `decode_bc1` against hand-worked Direct3D palette arithmetic. Only after
//! both pass does it time bounded `linearize` and decode batches and print
//! per-run samples. The sample count, dimensions and payload are fixed, so
//! runs are comparable on one machine; the numbers are host observations,
//! not formal benchmark results and not GPU measurements.
//!
//! Run with `cargo run --release -p xenora-texture --example bc1_linearize_bench`.

use std::time::Instant;

use xenora_texture::{TiledBc1, decode_bc1};

/// Texel dimensions of the benchmarked level. 2048x2048 is 512x512 BC1
/// blocks, matching the detiling size already reported by the native
/// benchmark suite so the two can be read side by side.
const WIDTH: usize = 2048;
const HEIGHT: usize = 2048;
const BLOCK_BYTES: usize = 8;
const TILE_BLOCKS: usize = 2;
const TILE_BYTES: usize = TILE_BLOCKS * TILE_BLOCKS * BLOCK_BYTES;
const WARMUP: usize = 2;
const SAMPLES: usize = 7;

/// Deterministic SplitMix64 filler: the payload is fixed across runs.
fn fill(bytes: &mut [u8]) {
    let mut state = 0x0B1C_1D1E_5EED_CAFEu64;
    for chunk in bytes.chunks_mut(8) {
        state = state
            .wrapping_add(0x9E37_79B9_7F4A_7C15)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9)
            .wrapping_add(0x94D0_49BB_1331_11EB);
        for (byte, shift) in chunk.iter_mut().zip((0..8).step_by(1)) {
            *byte = (state >> (8 * shift)) as u8;
        }
    }
}

/// Independent transcription of the documented layout: block (x, y) of a
/// level with `blocks_wide` blocks per row lives at tile
/// (y/2)*(blocks_wide+1)/2 + x/2, offset within_tile*8.
fn documented_offset(blocks_wide: usize, x: usize, y: usize) -> usize {
    let tiles_wide = blocks_wide.div_ceil(TILE_BLOCKS);
    let tile = (y / TILE_BLOCKS) * tiles_wide + x / TILE_BLOCKS;
    let within = (y % TILE_BLOCKS) * TILE_BLOCKS + x % TILE_BLOCKS;
    tile * TILE_BYTES + within * BLOCK_BYTES
}

/// Splits a deterministic u64 sequence into sampled block coordinates.
fn samples() -> Vec<(usize, usize)> {
    let mut state = 0xA11C_E5E5u64;
    (0..4096)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let x = (state >> 33) as usize % (WIDTH / 4);
            let y = (state >> 13) as usize % (HEIGHT / 4);
            (x, y)
        })
        .collect()
}

fn gate_layout(tiled: &[u8]) {
    let blocks_wide = WIDTH.div_ceil(4);
    let blocks_high = HEIGHT.div_ceil(4);
    let linear = TiledBc1::new(tiled, WIDTH, HEIGHT, 1, 1)
        .expect("valid layout")
        .linearize(0, 0)
        .expect("linearize");
    assert_eq!(
        linear.len(),
        blocks_wide * blocks_high * BLOCK_BYTES,
        "linear length"
    );
    for (x, y) in samples() {
        let expected = &tiled[documented_offset(blocks_wide, x, y)..][..BLOCK_BYTES];
        let got = &linear[(y * blocks_wide + x) * BLOCK_BYTES..][..BLOCK_BYTES];
        assert_eq!(expected, got, "block ({x}, {y})");
    }

    // A 20x12-texel level has an odd 5x3-block footprint, so its padded
    // storage holds 3x2 tiles while the linear copy keeps 5x3 blocks. Every
    // logical block is checked against the transcribed offset formula,
    // including the right and bottom tile padding.
    let small_wide = 20usize.div_ceil(4);
    let small_high = 12usize.div_ceil(4);
    let small_padded = small_wide.div_ceil(2) * small_high.div_ceil(2) * TILE_BYTES;
    let mut small_padded_bytes = vec![0u8; small_padded];
    fill(&mut small_padded_bytes);
    let small_linear = TiledBc1::new(&small_padded_bytes, 20, 12, 1, 1)
        .expect("valid layout")
        .linearize(0, 0)
        .expect("linearize");
    assert_eq!(
        small_linear.len(),
        small_wide * small_high * BLOCK_BYTES,
        "small linear length"
    );
    for y in 0..small_high {
        for x in 0..small_wide {
            let expected =
                &small_padded_bytes[documented_offset(small_wide, x, y)..][..BLOCK_BYTES];
            let got = &small_linear[(y * small_wide + x) * BLOCK_BYTES..][..BLOCK_BYTES];
            assert_eq!(expected, got, "small block ({x}, {y})");
        }
    }
}

fn gate_decode() {
    // Color0 = 0xF800 (red), color1 = 0x07E0 (green), so the block is in the
    // four-colour mode. The first index byte repeats the four palette
    // entries over texels 0 to 3. Bit replication expands 5- and 6-bit
    // endpoint channels to 255, and Direct3D rounds palette interpolation
    // down: index 2 = (2*255 + 0) / 3 = 170 red and 255 / 3 = 85 green;
    // index 3 is the swap.
    let block = [
        0x00, 0xf8, 0xe0, 0x07, 0xe4, 0xe4, 0xe4, 0xe4, // color0, color1, indices
    ];
    let texels = decode_bc1(block);
    assert_eq!(texels[0], [255, 0, 0, 255], "index 0");
    assert_eq!(texels[1], [0, 255, 0, 255], "index 1");
    assert_eq!(texels[2], [170, 85, 0, 255], "index 2");
    assert_eq!(texels[3], [85, 170, 0, 255], "index 3");
}

fn median(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    values[values.len() / 2]
}

fn main() {
    let mut tiled = vec![0u8; TILE_BYTES * (WIDTH / 4 / 2) * (HEIGHT / 4 / 2)];
    fill(&mut tiled);
    gate_layout(&tiled);
    gate_decode();
    println!("correctness gates passed (tile layout and BC1 decode)");

    let texture = TiledBc1::new(&tiled, WIDTH, HEIGHT, 1, 1).expect("valid layout");
    let mut linearize_runs = Vec::with_capacity(SAMPLES);
    let mut decode_runs = Vec::with_capacity(SAMPLES);
    let mut checksums = Vec::with_capacity(SAMPLES);
    for round in 0..WARMUP + SAMPLES {
        let start = Instant::now();
        let linear = texture.linearize(0, 0).expect("linearize");
        let linearize_nanos = start.elapsed().as_nanos();
        let start = Instant::now();
        // The checksum keeps the decode loop from being optimized away and
        // is compared across rounds for stability.
        let mut checksum = 0u64;
        for block in linear.chunks(BLOCK_BYTES) {
            let block: [u8; BLOCK_BYTES] = block.try_into().expect("block");
            let texel = decode_bc1(block)[0];
            checksum = checksum
                .wrapping_mul(31)
                .wrapping_add(u32::from(texel[0]) as u64);
        }
        let decode_nanos = start.elapsed().as_nanos();
        checksums.push(checksum);
        if round >= WARMUP {
            linearize_runs.push(linearize_nanos);
            decode_runs.push(decode_nanos);
        }
    }
    assert!(
        checksums.windows(2).all(|pair| pair[0] == pair[1]),
        "decode checksum must be stable"
    );

    let blocks = (WIDTH / 4) * (HEIGHT / 4);
    let in_bytes = TILE_BYTES * (WIDTH / 8) * (HEIGHT / 8);
    let out_bytes = blocks * BLOCK_BYTES;
    println!("dimensions: {WIDTH}x{HEIGHT} texels, {blocks} BC1 blocks, 1 level, 1 layer");
    println!("bytes: {in_bytes} padded in, {out_bytes} linear out");
    println!("samples: {SAMPLES} timed after {WARMUP} warm-up rounds");
    let mut sorted = linearize_runs.clone();
    let lmin = *sorted.iter().min().expect("samples");
    let lmax = *sorted.iter().max().expect("samples");
    let lmedian = median(&mut sorted);
    println!("linearize: median {lmedian} ns, min {lmin} ns, max {lmax} ns");
    println!(
        "linearize throughput: {} MiB/s in, {} MiB/s out",
        in_bytes as u128 * 1_000_000_000 / lmedian / 1_048_576,
        out_bytes as u128 * 1_000_000_000 / lmedian / 1_048_576
    );
    let mut sorted = decode_runs.clone();
    let dmin = *sorted.iter().min().expect("samples");
    let dmax = *sorted.iter().max().expect("samples");
    let dmedian = median(&mut sorted);
    println!("decode pass: median {dmedian} ns, min {dmin} ns, max {dmax} ns");
    println!(
        "decode throughput: {} blocks/ms, {} texels/ms",
        blocks as u128 * 1_000_000 / dmedian,
        (blocks as u128 * 16) * 1_000_000 / dmedian
    );
    println!(
        "note: host-only CPU observations on this machine; not a GPU or formal benchmark result"
    );
}
