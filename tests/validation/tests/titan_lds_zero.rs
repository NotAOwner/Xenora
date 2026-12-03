// SPDX-License-Identifier: GPL-3.0-or-later

//! Zero-identity witnesses for the synthetic binary32 LDS add contract.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{Architecture::Gfx1030, ENTRY_POINT, compile};

const STATIC: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-zero-fixtures/titan-lds-zero-static.bin");
const DYNAMIC: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-lds-zero-fixtures/titan-lds-zero-dynamic.bin");
const DYNAMIC_UPDATED: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-lds-zero-fixtures/titan-lds-zero-dynamic-updated.bin"
);
const DYNAMIC_OLD: &[u8] = include_bytes!(
    "../../../fixtures/rdna2/titan-lds-zero-fixtures/titan-lds-zero-dynamic-old.bin"
);

#[derive(Clone, Copy, Debug)]
enum Readback {
    Updated,
    OldAndUpdatedXor,
    Old,
}

const WITNESSES: [(&[u8], Readback); 4] = [
    (STATIC, Readback::Updated),
    (DYNAMIC, Readback::OldAndUpdatedXor),
    (DYNAMIC_UPDATED, Readback::Updated),
    (DYNAMIC_OLD, Readback::Old),
];
const POS_ZERO: u32 = 0;
const NEG_ZERO: u32 = 0x8000_0000;
const QUIET_BIT: u32 = 0x0040_0000;
#[cfg(not(debug_assertions))]
const REPETITIONS: usize = 48;
const SIZE: usize = 4096;

fn literal(code: &[u8], word: u32) -> Vec<u8> {
    let mut patched = code.to_vec();
    let placeholder = 0x1234_5678u32.to_le_bytes();
    let offset = code
        .windows(4)
        .position(|word| word == placeholder)
        .unwrap();
    assert_eq!(offset % 4, 0);
    assert_eq!(
        code.windows(4).filter(|word| *word == placeholder).count(),
        1
    );
    patched[offset..offset + 4].copy_from_slice(&word.to_le_bytes());
    patched
}

// Both zero encodings, every exponent, both signs and directed mantissas
// including subnormal edges, maximum finite, infinities and qNaN/sNaN.
fn input_words(size: usize) -> Vec<u32> {
    let mut words = vec![
        POS_ZERO,
        NEG_ZERO,
        1,
        0x8000_0001,
        0x007f_ffff,
        0x807f_ffff,
        0x0080_0000,
        0x8080_0000,
        0x7f7f_ffff,
        0xff7f_ffff,
        0x7f80_0000,
        0xff80_0000,
        0x7fc1_2345,
        0xffc1_2345,
        0x7f81_2345,
        0xff81_2345,
    ];
    for exponent in 0..=255u32 {
        for sign in [POS_ZERO, NEG_ZERO] {
            for mantissa in [0, 1, 0x003f_ffff, 0x0040_0000, 0x007f_ffff] {
                words.push(sign | (exponent << 23) | mantissa);
            }
        }
    }
    words.into_iter().cycle().take(size).collect()
}

// Exact RNE identity stated independently of the integer alignment algorithm.
// Later public AMD documentation supplies the synthetic NaN quieting rule.
// With exactly one nonzero operand, the identity retains every finite bit and
// infinity sign; two zeros are negative only when both inputs are negative.
fn zero_sum(zero: u32, other: u32) -> u32 {
    assert!(matches!(zero, POS_ZERO | NEG_ZERO));
    match (zero, other) {
        (NEG_ZERO, NEG_ZERO) => NEG_ZERO,
        (_, POS_ZERO | NEG_ZERO) => POS_ZERO,
        (_, word) if f32::from_bits(word).is_nan() => word | QUIET_BIT,
        (_, word) => word,
    }
}

fn expected_words(readback: Readback, zero: u32, input: &[u32]) -> Vec<u32> {
    input
        .iter()
        .map(|&word| match readback {
            Readback::Updated => zero_sum(zero, word),
            Readback::OldAndUpdatedXor => zero_sum(zero, word) ^ zero,
            Readback::Old => zero,
        })
        .collect()
}

#[test]
fn zero_identities_match_both_references() {
    for (code, readback) in WITNESSES {
        for zero in [POS_ZERO, NEG_ZERO] {
            let patched = literal(code, zero);
            assert!(
                compile(Gfx1030, &patched)
                    .unwrap()
                    .msl
                    .contains("xenora_lds_f32_add(expected, operand)")
            );
            for size in [1, 33, 257, SIZE] {
                let input = input_words(size);
                let expected = expected_words(readback, zero, &input);
                assert_eq!(xenora_ref::execute(&patched, &input).unwrap(), expected);
                assert_eq!(
                    independent_ref::execute(&patched, &input).unwrap(),
                    expected
                );
            }
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn zero_identity_returns_exact_words_on_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().unwrap();
    let mut launches = 0;
    let mut count = 0;
    for (code, readback) in WITNESSES {
        for zero in [POS_ZERO, NEG_ZERO] {
            let shader = compile(Gfx1030, &literal(code, zero)).unwrap();
            for width in [32, 64, 96, 512] {
                for size in [1usize, 33, 257, 1024, SIZE]
                    .into_iter()
                    .filter(|size| size.div_ceil(width) <= 64)
                {
                    let input = input_words(size);
                    let output = gpu
                        .run_words_with_group_width(&shader.msl, ENTRY_POINT, &input, width)
                        .unwrap()
                        .output;
                    assert_eq!(
                        output,
                        expected_words(readback, zero, &input),
                        "{readback:?}, zero={zero:#010x}, width={width}, size={size}"
                    );
                    launches += 1;
                    count += size;
                }
            }
        }
    }
    eprintln!(
        "TITAN LDS zero: {launches} launches, {count} word comparisons on {}",
        gpu.device_name()
    );
}

#[cfg(not(debug_assertions))]
fn median(samples: &mut [f64]) -> f64 {
    samples.sort_by(f64::total_cmp);
    let mid = samples.len() / 2;
    (samples[mid - 1] + samples[mid]) / 2.0
}

// To reproduce: supply the exact parent helper via TITAN_LDS_BASELINE and
// run this one test in release, validation disabled, on an idle native host.
#[cfg(not(debug_assertions))]
#[test]
#[ignore = "manual correctness-gated native release benchmark"]
fn compare_baseline_and_candidate_zero_workloads() {
    assert_ne!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_ne!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let baseline = std::fs::read_to_string(
        std::env::var_os("TITAN_LDS_BASELINE").expect("path to exact parent helper"),
    )
    .unwrap();
    let candidate = include_str!("../../../crates/shader/src/lds_f32_add.metal");
    assert_ne!(baseline, candidate);
    let gpu = NativeCompute::new().unwrap();
    let input: Vec<_> = (0..SIZE)
        .map(|index| ((index % 31 + 1) as f32).to_bits())
        .collect();
    for (name, addend, increments) in [
        ("zero-addend", POS_ZERO, 0),
        ("nonzero-control", 0x3f80_0000, REPETITIONS),
    ] {
        let expected: Vec<_> = input
            .iter()
            .map(|&bits| (f32::from_bits(bits) + increments as f32).to_bits())
            .collect();
        let code = literal(STATIC, addend);
        assert_eq!(xenora_ref::execute(&code, &input).unwrap(), expected);
        assert_eq!(independent_ref::execute(&code, &input).unwrap(), expected);
        let shader = compile(Gfx1030, &code).unwrap();
        assert_eq!(shader.msl.matches(candidate).count(), 1);
        let old_shader = shader.msl.replacen(candidate, &baseline, 1);
        let sources = [old_shader.as_str(), shader.msl.as_str()];
        // Warm both Metal pipelines and establish correctness before timing.
        for _ in 0..4 {
            for source in sources {
                let profile = gpu.run_words_profiled(source, ENTRY_POINT, &input).unwrap();
                assert_eq!(profile.output, expected);
            }
        }
        let mut gpu_samples = [Vec::new(), Vec::new()];
        let mut host_samples = [Vec::new(), Vec::new()];
        for pair in 0..30 {
            let order = if pair % 2 == 0 { [0, 1] } else { [1, 0] };
            for index in order {
                let profile = gpu
                    .run_words_profiled(sources[index], ENTRY_POINT, &input)
                    .unwrap();
                assert_eq!(profile.output, expected);
                assert_eq!(profile.library_seconds, 0.0, "warm library cache");
                assert_eq!(profile.pipeline_seconds, 0.0, "warm pipeline cache");
                assert!(profile.gpu_seconds.is_finite() && profile.gpu_seconds > 0.0);
                gpu_samples[index].push(profile.gpu_seconds * 1e6);
                host_samples[index].push(profile.host_seconds * 1e6);
            }
        }
        for (index, variant) in ["parent", "candidate"].into_iter().enumerate() {
            eprintln!(
                "{name} {variant} gpu_us={:?}; host_us={:?}",
                gpu_samples[index], host_samples[index]
            );
            let gpu_median = median(&mut gpu_samples[index]);
            let host_median = median(&mut host_samples[index]);
            eprintln!(
                "{name} {variant}: 30 paired samples, gpu median {gpu_median:.3}us, host median {host_median:.3}us"
            );
        }
    }
}
