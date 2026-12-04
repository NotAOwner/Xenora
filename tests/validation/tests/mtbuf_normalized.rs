// SPDX-License-Identifier: GPL-3.0-or-later

//! Separate raw-input and raw-output witnesses for the normalized MTBUF formats.
//! AMD RDNA 2 ISA guide §8.1.3, §8.1.5, and Table 47 establish floating-point
//! VGPRs, whole-record checks, and packed component widths. Exact normalized
//! conversion rounding and special values below follow the documented
//! bounded Xenora model.

#[path = "operand_domains/harness.rs"]
#[allow(dead_code)]
mod harness;
#[path = "../independent_ref.rs"]
mod independent_ref;

use harness::Case;

struct Format {
    name: &'static str,
    load: &'static [u8],
    indexed_load: &'static [u8],
    store: &'static [u8],
    components: usize,
    bits: u32,
    signed: bool,
}

const FORMATS: [Format; 6] = [
    Format {
        name: "16x2 UNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x2-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x2-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x2-store.bin"),
        components: 2,
        bits: 16,
        signed: false,
    },
    Format {
        name: "16x2 SNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x2-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x2-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x2-store.bin"),
        components: 2,
        bits: 16,
        signed: true,
    },
    Format {
        name: "8x4 UNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-8x4-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-8x4-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-8x4-store.bin"),
        components: 4,
        bits: 8,
        signed: false,
    },
    Format {
        name: "8x4 SNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-8x4-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-8x4-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-8x4-store.bin"),
        components: 4,
        bits: 8,
        signed: true,
    },
    Format {
        name: "16x4 UNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x4-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x4-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-unorm-16x4-store.bin"),
        components: 4,
        bits: 16,
        signed: false,
    },
    Format {
        name: "16x4 SNORM",
        load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x4-load.bin"),
        indexed_load: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x4-indexed-load.bin"),
        store: include_bytes!("../../../fixtures/rdna2/mtbuf-snorm-16x4-store.bin"),
        components: 4,
        bits: 16,
        signed: true,
    },
];

fn load_case(format: &Format, indexed: bool) -> Case {
    // Byte and halfword minimums, maximums, zero, both signs, and
    // intermediate values in distinct component positions.
    let mut input = vec![
        0x8001_7fff,
        0x7f80_ff01,
        0x0080_ff7f,
        0x0000_ffff,
        0x8000_4000,
        0x0123_fedc,
        0xabcd_0123,
        0xdead_beef,
        0x8000_7fff,
        0x8001_0000,
        0xff00_8100,
        0x7f00_807e,
        0x0102_0304,
        0x1122_3344,
        0x5566_7788,
        0xaabb_ccdd,
        0x89ab_cdef,
    ];
    let component_bytes = format.bits as usize / 8;
    let memory_bytes = format.components * component_bytes;
    if indexed {
        let last_record = input.len() / (memory_bytes / 4);
        // A huge index (which used to wrap for two-word records), a valid
        // record, an incomplete or absent final record, another valid record,
        // and a final very large index.
        input[..5].copy_from_slice(&[
            if memory_bytes == 8 {
                0x8000_0000
            } else {
                u32::MAX
            },
            2,
            last_record as u32,
            1,
            u32::MAX,
        ]);
    }
    let bytes: Vec<u8> = input.iter().copied().flat_map(u32::to_le_bytes).collect();
    let expected = (0..input.len())
        .map(|index| {
            // The raw store observes consecutive components at a distinct
            // address, including when the requested typed record is absent.
            let lane = index / format.components;
            let component = index % format.components;
            let record = if indexed {
                u64::from(input[lane])
            } else {
                lane as u64
            };
            let record_start = record * memory_bytes as u64;
            if record_start + memory_bytes as u64 > bytes.len() as u64 {
                return 0;
            }
            let start = record_start as usize + component * component_bytes;
            let encoded = if component_bytes == 1 {
                i64::from(bytes[start])
            } else {
                i64::from(u16::from_le_bytes([bytes[start], bytes[start + 1]]))
            };
            let value = if format.signed {
                let sign_limit = 1_i64 << (format.bits - 1);
                let signed = if encoded >= sign_limit {
                    encoded - 2 * sign_limit
                } else {
                    encoded
                };
                (signed as f64 / (sign_limit - 1) as f64).max(-1.0)
            } else {
                encoded as f64 / ((1_u64 << format.bits) - 1) as f64
            };
            (value as f32).to_bits()
        })
        .collect();
    Case {
        form: "typed load",
        family: "normalized load",
        label: format!(
            "{} {}",
            format.name,
            if indexed {
                "indexed bounds"
            } else {
                "packed input"
            }
        ),
        code: if indexed {
            format.indexed_load
        } else {
            format.load
        }
        .to_vec(),
        input,
        expected,
    }
}

fn store_case(format: &Format, label: &str, values: &[f32], packed: &[u32]) -> Case {
    assert_eq!(values.len(), format.components);
    assert_eq!(packed.len(), format.components * format.bits as usize / 32);
    // Each lane reads the same raw source components at index zero, then
    // writes a distinct typed record. An incomplete final record stays zero.
    let mut input: Vec<u32> = values.iter().map(|value| value.to_bits()).collect();
    input.extend([0xdead_beef; 3]);
    let mut expected = vec![0; input.len()];
    for record in expected.chunks_exact_mut(packed.len()) {
        record.copy_from_slice(packed);
    }
    Case {
        form: "typed store",
        family: "normalized store",
        label: format!("{} {label}", format.name),
        code: format.store.to_vec(),
        input,
        expected,
    }
}

fn cases() -> Vec<Case> {
    let mut cases = FORMATS
        .iter()
        .flat_map(|format| [load_case(format, false), load_case(format, true)])
        .collect::<Vec<_>>();
    let below_half = f32::from_bits(0x3eff_ffff);
    let above_half = f32::from_bits(0x3f00_0001);
    let nan = f32::from_bits(0x7fc1_2345);
    let inf = f32::INFINITY;
    for (format, values, packed, special, special_packed, near_half, near_packed) in [
        (
            &FORMATS[0],
            &[0.0, 1.0][..],
            &[0xffff_0000][..],
            &[nan, inf][..],
            &[0xffff_0000][..],
            &[below_half, above_half][..],
            &[0x8000_7fff][..],
        ),
        (
            &FORMATS[1],
            &[-1.0, 1.0],
            &[0x7fff_8001],
            &[nan, -inf],
            &[0x8001_0000],
            &[below_half, above_half],
            &[0x4000_3fff],
        ),
        (
            &FORMATS[2],
            &[0.0, 0.5, 1.0, 0.25],
            &[0x40ff_8000],
            &[nan, inf, -inf, -0.25],
            &[0x0000_ff00],
            &[below_half, 0.5, above_half, -0.5],
            &[0x0080_807f],
        ),
        (
            &FORMATS[3],
            &[-1.0, -0.5, 0.5, 1.0],
            &[0x7f40_c081],
            &[nan, -inf, inf, -2.0],
            &[0x817f_8100],
            &[below_half, 0.5, above_half, -0.5],
            &[0xc040_403f],
        ),
        (
            &FORMATS[4],
            &[0.0, 0.5, 1.0, 0.25],
            &[0x8000_0000, 0x4000_ffff],
            &[nan, inf, -inf, -0.25],
            &[0xffff_0000, 0],
            &[below_half, 0.5, above_half, -0.5],
            &[0x8000_7fff, 0x0000_8000],
        ),
        (
            &FORMATS[5],
            &[-1.0, -0.5, 0.5, 1.0],
            &[0xc000_8001, 0x7fff_4000],
            &[nan, -inf, inf, -2.0],
            &[0x8001_0000, 0x8001_7fff],
            &[below_half, 0.5, above_half, -0.5],
            &[0x4000_3fff, 0xc000_4000],
        ),
    ] {
        // The expected packed words above are literal known answers for
        // endpoints, tie boundaries, clamping, and the NaN rule.
        cases.push(store_case(format, "endpoints", values, packed));
        cases.push(store_case(
            format,
            "special values",
            special,
            special_packed,
        ));
        cases.push(store_case(
            format,
            "halfway neighbors",
            near_half,
            near_packed,
        ));
    }
    // Each scaled binary32 product is exactly halfway above an even
    // integer. The independently derived literals distinguish ties-to-even
    // from away-from-zero rounding and from rounding the exact f64 product
    // directly to an integer.
    let unorm_tie = f32::from_bits(0x3b00_8081);
    let snorm8_tie = f32::from_bits(0x3d11_2245);
    let snorm16_tie = f32::from_bits(0x3c00_4101);
    for (format, values, packed) in [
        (&FORMATS[0], &[unorm_tie, 1.0][..], &[0xffff_0080][..]),
        (&FORMATS[1], &[snorm16_tie, -snorm16_tie], &[0xff00_0100]),
        (&FORMATS[2], &[unorm_tie, 1.0, 0.5, 0.25], &[0x4080_ff00]),
        (
            &FORMATS[3],
            &[snorm8_tie, -snorm8_tie, -1.0, 1.0],
            &[0x7f81_fc04],
        ),
        (
            &FORMATS[4],
            &[unorm_tie, 1.0, 0.5, 0.25],
            &[0xffff_0080, 0x4000_8000],
        ),
        (
            &FORMATS[5],
            &[snorm16_tie, -snorm16_tie, -1.0, 1.0],
            &[0xff00_0100, 0x7fff_8001],
        ),
    ] {
        cases.push(store_case(format, "even tie", values, packed));
    }
    cases
}

#[test]
fn normalized_formats_match_independent_expectations_on_cpu() {
    let cases = cases();
    harness::check_reference(&cases).assert_none("production compiler/reference");
    for case in cases {
        assert_eq!(
            independent_ref::execute(&case.code, &case.input),
            Ok(case.expected),
            "{}",
            case.label
        );
    }
}

#[test]
#[ignore = "requires a native Metal device with API and shader validation"]
fn normalized_formats_match_independent_expectations_on_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let cases = cases();
    let (failures, programs) = harness::check_metal_zeroed(&cases);
    failures.assert_none("native Metal disagrees with expected normalized data");
    eprintln!(
        "{} normalized Metal cases in {programs} programs",
        cases.len()
    );
}
