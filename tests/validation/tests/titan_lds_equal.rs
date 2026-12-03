// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact LDS addition of equal and adjacent binary32 magnitudes.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{Architecture::Gfx1030, ENTRY_POINT, compile};

const REPEATED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/repeated.bin");
const RETURN_OLD: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/return-old.bin");
const RETURN_UPDATED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/return-updated.bin");

const SIGN: u32 = 0x8000_0000;
const INF: u32 = 0x7f80_0000;
const QUIET: u32 = 0x0040_0000;
const SIZE: usize = 4096;
const MASKS: [u32; 5] = [0, SIGN, 1, SIGN | 1, 0x0080_0000];

const WITNESSES: [(&[u8], bool); 3] = [
    (REPEATED, false),
    (RETURN_OLD, true),
    (RETURN_UPDATED, false),
];

fn fixture(code: &[u8], mask: u32) -> Vec<u8> {
    let marker = 0x1234_5678u32.to_le_bytes();
    let mut offsets = code
        .windows(4)
        .enumerate()
        .filter_map(|(offset, word)| (word == marker).then_some(offset));
    let offset = offsets.next().unwrap();
    assert_eq!(offset % 4, 0);
    assert_eq!(offsets.next(), None);
    let mut result = code.to_vec();
    result[offset..offset + 4].copy_from_slice(&mask.to_le_bytes());
    result
}

fn input_words(size: usize) -> Vec<u32> {
    let mut words = vec![
        0,
        SIGN,
        1,
        SIGN | 1,
        0x003f_ffff,
        0x0040_0000,
        0x007f_ffff,
        0x0080_0000,
        0x0080_0001,
        0x3f80_0000,
        0x7eff_ffff,
        0x7f00_0000,
        0x7f7f_ffff,
        INF,
        SIGN | INF,
        0x7f80_0123,
        0xff80_0123,
        0x7fc0_0123,
        0xffc0_0123,
    ];
    for exponent in 0..=255 {
        for sign in [0, SIGN] {
            for mantissa in [
                0,
                1,
                0x003f_ffff,
                0x0040_0000,
                0x0040_0001,
                0x007f_fffe,
                0x007f_ffff,
            ] {
                words.push(sign | (exponent << 23) | mantissa);
            }
        }
    }
    words.into_iter().cycle().take(size).collect()
}

// The selected masks change at most the lowest exponent bit. For finite
// operands, their exponents differ by at most one, so binary64 represents the
// sum exactly and the single conversion to binary32 rounds to nearest even.
// The independent synthetic special-value rule precedes the arithmetic.
fn expected_sum(a: u32, b: u32) -> u32 {
    if a & !SIGN > INF {
        return a | QUIET;
    }
    if b & !SIGN > INF {
        return b | QUIET;
    }
    if a & !SIGN == INF && b & !SIGN == INF && a != b {
        return 0xffc0_0000;
    }
    ((f64::from(f32::from_bits(a)) + f64::from(f32::from_bits(b))) as f32).to_bits()
}

fn expected(input: &[u32], mask: u32, old: bool) -> Vec<u32> {
    input
        .iter()
        .map(|&a| if old { a } else { expected_sum(a, a ^ mask) })
        .collect()
}

#[test]
fn independent_binary32_oracle_matches_literal_edge_anchors() {
    for (a, b, result) in [
        (0x0000_0001, 0x0000_0001, 0x0000_0002),
        (0x003f_ffff, 0x003f_ffff, 0x007f_fffe),
        (0x0040_0000, 0x0040_0000, 0x0080_0000),
        (0x007f_ffff, 0x007f_ffff, 0x00ff_fffe),
        (0x0080_0000, 0x0080_0000, 0x0100_0000),
        (0x7eff_ffff, 0x7eff_ffff, 0x7f7f_ffff),
        (0x7f00_0000, 0x7f00_0000, INF),
        (0xff7f_ffff, 0xff7f_ffff, SIGN | INF),
        (0x0000_0001, 0x8000_0001, 0),
        (0x7f7f_ffff, 0xff7f_ffff, 0),
        (SIGN, SIGN, SIGN),
        (0, SIGN, 0),
        (INF, SIGN | INF, 0xffc0_0000),
        (0x7f80_0123, 0xff80_0123, 0x7fc0_0123),
        (0xff80_0123, 0x7f80_0123, 0xffc0_0123),
        (0x0080_0000, 0x807f_ffff, 0x0000_0001),
        (0x0080_0001, 0x8080_0000, 0x0000_0001),
    ] {
        assert_eq!(expected_sum(a, b), result, "{a:08x} + {b:08x}");
    }
}

#[test]
fn equal_and_adjacent_magnitudes_match_both_cpu_references() {
    for (code, old) in WITNESSES {
        for mask in MASKS {
            let patched = fixture(code, mask);
            assert!(
                compile(Gfx1030, &patched)
                    .unwrap()
                    .msl
                    .contains("xenora_lds_f32_add(expected, operand)")
            );
            for size in [1, 33, 257, SIZE] {
                let input = input_words(size);
                let answer = expected(&input, mask, old);
                assert_eq!(xenora_ref::execute(&patched, &input).unwrap(), answer);
                assert_eq!(independent_ref::execute(&patched, &input).unwrap(), answer);
            }
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn equal_and_adjacent_magnitudes_match_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let gpu = NativeCompute::new().unwrap();
    let mut launches = 0;
    let mut words = 0;
    for (code, old) in WITNESSES {
        for mask in MASKS {
            let shader = compile(Gfx1030, &fixture(code, mask)).unwrap();
            for width in [32, 64, 96, 512] {
                for size in [1usize, 33, 257, SIZE]
                    .into_iter()
                    .filter(|n| n.div_ceil(width) <= 64)
                {
                    let input = input_words(size);
                    let result = gpu
                        .run_words_with_group_width(&shader.msl, ENTRY_POINT, &input, width)
                        .unwrap();
                    assert_eq!(
                        result.output,
                        expected(&input, mask, old),
                        "old={old}, mask={mask:08x}, width={width}, size={size}"
                    );
                    launches += 1;
                    words += size;
                }
            }
        }
    }
    eprintln!(
        "{launches} native launches, {words} exact word comparisons on {}",
        gpu.device_name()
    );
}

#[cfg(not(debug_assertions))]
fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    let middle = samples.len() / 2;
    (samples[middle - 1] + samples[middle]) / 2.0
}

#[cfg(not(debug_assertions))]
#[test]
#[ignore = "manual correctness-gated native release benchmark"]
fn compare_equal_and_unequal_magnitude_workloads() {
    assert_ne!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_ne!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let baseline = include_str!("../../../crates/shader/src/lds_f32_add.metal");
    let candidate = std::fs::read_to_string(
        std::env::var_os("TITAN_LDS_CANDIDATE").expect("path to the candidate helper"),
    )
    .unwrap();
    assert_ne!(baseline, candidate);
    let gpu = NativeCompute::new().unwrap();
    let input: Vec<_> = (0..SIZE)
        .map(|i| {
            let bits = ((i % 31 + 1) as f32).to_bits();
            if i % 2 == 0 { bits } else { bits | SIGN }
        })
        .collect();
    let higher: Vec<_> = input.iter().map(|bits| bits | 1).collect();
    let mixed: Vec<_> = input
        .iter()
        .enumerate()
        .map(|(i, bits)| bits | ((i / 2) & 1) as u32)
        .collect();
    let zeros: Vec<_> = (0..SIZE)
        .map(|i| if i % 2 == 0 { 0 } else { SIGN })
        .collect();
    for (label, mask, data) in [
        ("equal same sign", 0, input.as_slice()),
        ("equal opposite signs", SIGN, input.as_slice()),
        ("unequal same sign lower", 1, input.as_slice()),
        ("unequal same sign higher", 1, higher.as_slice()),
        ("unequal opposite signs mixed", SIGN | 1, mixed.as_slice()),
        ("zero versus nonzero", 0x0080_0000, zeros.as_slice()),
    ] {
        let code = fixture(REPEATED, mask);
        let answer = expected(data, mask, false);
        assert_eq!(xenora_ref::execute(&code, data).unwrap(), answer);
        assert_eq!(independent_ref::execute(&code, data).unwrap(), answer);
        let shader = compile(Gfx1030, &code).unwrap();
        assert_eq!(shader.msl.matches(baseline).count(), 1);
        let candidate_shader = shader.msl.replacen(baseline, &candidate, 1);
        let sources = [shader.msl.as_str(), candidate_shader.as_str()];
        for _ in 0..4 {
            for source in sources {
                assert_eq!(
                    gpu.run_words_profiled(source, ENTRY_POINT, data)
                        .unwrap()
                        .output,
                    answer
                );
            }
        }
        let mut gpu_times = [Vec::new(), Vec::new()];
        let mut host_times = [Vec::new(), Vec::new()];
        for pair in 0..30 {
            for index in if pair % 2 == 0 { [0, 1] } else { [1, 0] } {
                let profile = gpu
                    .run_words_profiled(sources[index], ENTRY_POINT, data)
                    .unwrap();
                assert_eq!(profile.output, answer);
                assert_eq!(profile.library_seconds, 0.0);
                assert_eq!(profile.pipeline_seconds, 0.0);
                assert!(profile.gpu_seconds.is_finite() && profile.gpu_seconds > 0.0);
                gpu_times[index].push(profile.gpu_seconds * 1e6);
                host_times[index].push(profile.host_seconds * 1e6);
            }
        }
        for (index, variant) in ["parent", "candidate"].into_iter().enumerate() {
            eprintln!(
                "{label} {variant} GPU µs={:?}; host µs={:?}",
                gpu_times[index], host_times[index]
            );
            eprintln!(
                "{label} {variant}: GPU median {:.3} µs; host median {:.3} µs",
                median(&mut gpu_times[index]),
                median(&mut host_times[index])
            );
        }
    }
}
