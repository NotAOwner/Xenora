// SPDX-License-Identifier: GPL-3.0-or-later

//! Exact wide and adjacent exponent-gap witnesses for LDS binary32 addition.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{Architecture::Gfx1030, ENTRY_POINT, compile};

const REPEATED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/repeated.bin");
const OLD: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/return-old.bin");
const UPDATED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-equal-fixtures/return-updated.bin");
const SIGN: u32 = 0x8000_0000;
const INF: u32 = 0x7f80_0000;
const FRAC: u32 = 0x007f_ffff;
const MASKS: [u32; 18] = [
    0x0c00_0000,
    0x0c80_0000,
    0x0d00_0000,
    0x0d80_0000,
    0x1000_0000,
    0x2000_0000,
    0x4000_0000,
    0x0cff_ffff,
    0x0d7f_ffff,
    0x8c00_0000,
    0x8c80_0000,
    0x8d00_0000,
    0x8d80_0000,
    0x9000_0000,
    0xa000_0000,
    0xc000_0000,
    0x8cff_ffff,
    0x8d7f_ffff,
];
const WITNESSES: [(&[u8], bool); 3] = [(REPEATED, false), (OLD, true), (UPDATED, false)];

const LITERAL_ANCHORS: [(u32, u32, u32); 16] = [
    (0x3f80_0000, 0x3380_0000, 0x3f80_0000),
    (0x3f80_0000, 0x3380_0001, 0x3f80_0001),
    (0x3f80_0001, 0x3380_0000, 0x3f80_0002),
    (0x3f80_0000, 0xb380_0000, 0x3f7f_ffff),
    (0x3f80_0000, 0xb300_0000, 0x3f80_0000),
    (0x3f80_0000, 0xb300_0001, 0x3f7f_ffff),
    (0x3f80_0000, 0xb2ff_ffff, 0x3f80_0000),
    (0xbf80_0000, 0x3300_0001, 0xbf7f_ffff),
    (0x0c80_0000, 0x8040_0000, 0x0c80_0000),
    (0x0c80_0000, 0x8040_0001, 0x0c7f_ffff),
    (0x0d00_0000, 0x807f_ffff, 0x0d00_0000),
    (0x0c00_0000, 0x007f_ffff, 0x0c00_0001),
    (0x7f7f_ffff, 0x7300_0000, INF),
    (0x7f7f_ffff, 0x72ff_ffff, 0x7f7f_ffff),
    (1, 1, 2),
    (SIGN, SIGN, SIGN),
];

fn fixture(code: &[u8], mask: u32) -> Vec<u8> {
    let (words, trailing) = code.as_chunks::<4>();
    assert!(trailing.is_empty());
    let mut markers = words
        .iter()
        .enumerate()
        .filter(|(_, word)| **word == 0x1234_5678u32.to_le_bytes());
    let offset = markers.next().unwrap().0 * 4;
    assert!(markers.next().is_none());
    let mut result = code.to_vec();
    result[offset..offset + 4].copy_from_slice(&mask.to_le_bytes());
    result
}

// Rust's binary32 addition on the native ARM64 CPU supplies a separate
// floating-point implementation. The synthetic NaN precedence is explicit.
fn expected_sum(a: u32, b: u32) -> u32 {
    if a & !SIGN > INF {
        return a | 0x0040_0000;
    }
    if b & !SIGN > INF {
        return b | 0x0040_0000;
    }
    if a & !SIGN == INF && b & !SIGN == INF && a != b {
        return 0xffc0_0000;
    }
    (f32::from_bits(a) + f32::from_bits(b)).to_bits()
}

fn expected(input: &[u32], mask: u32, old: bool) -> Vec<u32> {
    input
        .iter()
        .map(|&a| if old { a } else { expected_sum(a, a ^ mask) })
        .collect()
}

fn input_words() -> Vec<u32> {
    (0..=255)
        .flat_map(|exponent| {
            [0, SIGN].into_iter().flat_map(move |sign| {
                [0, 1, 0x003f_ffff, 0x0040_0000, FRAC - 1, FRAC]
                    .into_iter()
                    .map(move |fraction| sign | exponent << 23 | fraction)
            })
        })
        .collect()
}

#[test]
fn binary32_literal_threshold_witnesses() {
    for (a, b, sum) in LITERAL_ANCHORS {
        assert_eq!(expected_sum(a, b), sum, "{a:08x}+{b:08x}");
        assert_eq!(expected_sum(b, a), sum, "{b:08x}+{a:08x}");
        for (code, old) in WITNESSES {
            let patched = fixture(code, a ^ b);
            let result = if old { vec![a, b] } else { vec![sum, sum] };
            assert_eq!(xenora_ref::execute(&patched, &[a, b]).unwrap(), result);
            assert_eq!(independent_ref::execute(&patched, &[a, b]).unwrap(), result);
        }
    }
}

#[test]
fn exponent_gap_cpu_reference_matrix() {
    let input = input_words();
    for (code, old) in WITNESSES {
        for mask in MASKS {
            let patched = fixture(code, mask);
            let answer = expected(&input, mask, old);
            assert_eq!(xenora_ref::execute(&patched, &input).unwrap(), answer);
            assert_eq!(independent_ref::execute(&patched, &input).unwrap(), answer);
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn exponent_gap_native_matrix() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    assert_eq!(
        std::env::var("MTL_SHADER_VALIDATION_ABORT_ON_FAULT").as_deref(),
        Ok("1")
    );
    let input = input_words();
    let gpu = NativeCompute::new().unwrap();
    let mut launches = 0;
    let mut words = 0;
    for (a, b, sum) in LITERAL_ANCHORS {
        for (code, old) in WITNESSES {
            let shader = compile(Gfx1030, &fixture(code, a ^ b)).unwrap();
            let answer = if old { vec![a, b] } else { vec![sum, sum] };
            let result = gpu
                .run_words_with_group_width(&shader.msl, ENTRY_POINT, &[a, b], 32)
                .unwrap();
            assert_eq!(result.output, answer, "{a:08x}+{b:08x}, old={old}");
            launches += 1;
            words += 2;
        }
    }
    for (code, old) in WITNESSES {
        for mask in MASKS {
            let shader = compile(Gfx1030, &fixture(code, mask)).unwrap();
            for (width, data) in [
                (32, &input[..33]),
                (64, &input[..257]),
                (96, input.as_slice()),
            ] {
                let result = gpu
                    .run_words_with_group_width(&shader.msl, ENTRY_POINT, data, width)
                    .unwrap();
                assert_eq!(
                    result.output,
                    expected(data, mask, old),
                    "old={old}, mask={mask:08x}, width={width}"
                );
                launches += 1;
                words += data.len();
            }
        }
    }
    eprintln!(
        "{launches} launches, {words} exact words on {}",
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
fn compare_exponent_gap_workloads() {
    assert_ne!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_ne!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let baseline = include_str!("../../../crates/shader/src/lds_f32_add.metal");
    let candidate =
        std::fs::read_to_string(std::env::var_os("TITAN_LDS_CANDIDATE").unwrap()).unwrap();
    assert_ne!(candidate, baseline);
    let gpu = NativeCompute::new().unwrap();
    let input: Vec<_> = (0..4096)
        .map(|i| {
            let value = ((i % 31 + 1) as f32).to_bits();
            if i % 2 == 0 { value } else { value | SIGN }
        })
        .collect();
    let zeros = vec![0; input.len()];
    let mixed: Vec<_> = input
        .iter()
        .enumerate()
        .map(|(i, &bits)| (bits & (SIGN | 0x007f_ffff)) | ((127 + (i % 8) as u32) << 23))
        .collect();
    let mixed_mask = 0x0f80_0000;
    let wide_lanes = mixed
        .iter()
        .filter(|&&a| {
            let b = a ^ mixed_mask;
            ((a >> 23) & 255).abs_diff((b >> 23) & 255) >= 26
        })
        .count();
    assert_eq!(wide_lanes, mixed.len() / 2);
    for (label, mask, data) in [
        ("gap >= 64 same sign", 0x2000_0000, input.as_slice()),
        ("gap >= 64 opposite sign", 0xa000_0000, input.as_slice()),
        ("mixed exponent gap", mixed_mask, mixed.as_slice()),
        ("equal magnitude", 0, input.as_slice()),
        ("adjacent magnitude", 1, input.as_slice()),
        ("opposite adjacent", SIGN | 1, input.as_slice()),
        ("zero operand", 0x0080_0000, zeros.as_slice()),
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
            }
        }
        for (index, variant) in ["parent", "candidate"].into_iter().enumerate() {
            eprintln!("{label} {variant}: samples {:?}", gpu_times[index]);
            eprintln!(
                "{label} {variant}: GPU median {:.3} µs",
                median(&mut gpu_times[index])
            );
        }
    }
}
