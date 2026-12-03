// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent known answers for mixed shared-indexed buffer operations.
#[path = "../independent_ref.rs"]
mod independent_ref;

use xenora_metal::NativeCompute;
use xenora_shader::{
    Architecture::Gfx1030, CompileOptions, ComputeOutputMemory, ENTRY_POINT, compile_with,
};

const MIXED: &[u8] =
    include_bytes!("../../../fixtures/rdna2/titan-buffer-fixtures/mixed-returning.bin");
// Every possible position of the end of an eight-word record, plus boundaries
// around a wave and a threadgroup, and shared addresses past lane 31.
const LENGTHS: [usize; 24] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 31, 32, 33, 63, 64, 65, 255, 256, 257, 258, 259, 260, 261, 262, 263,
];
const EDGES: [u32; 8] = [
    0,
    1,
    u32::MAX,
    0x8000_0000,
    0x7fff_ffff,
    0x7f80_0000,
    0x7fc0_0001,
    0xffff_fff0,
];

fn input(len: usize, phase: usize) -> Vec<u32> {
    (0..len)
        .map(|i| {
            if i % 8 == 7 {
                // Alternate comparison outcomes between records; reverse in
                // the second pattern. Partial reads still supply zero.
                if (i / 8 + phase).is_multiple_of(2) {
                    0
                } else {
                    0xdead_beef
                }
            } else if phase == 0 {
                // Rotate literal edge words through the loaded components.
                EDGES[(i / 8 + i % 8) % EDGES.len()]
            } else {
                // A second pattern distinguishes global addresses.
                EDGES[(i + phase) % EDGES.len()] ^ (i as u32).wrapping_mul(0x9e37_79b9)
            }
        })
        .collect()
}

// Derive a shared output record from ADR 0005 and the listing. The input and
// output are different images, and the disjoint writes never change an
// atomic's initial zero. Missing components of the x4 read are zero; missing
// output components are dropped independently. The compare operand (the
// second VGPR of the CAS pair) survives the returning instruction.
fn expected(data: &[u32]) -> Vec<u32> {
    let mut out = vec![0; data.len()];
    for (source, destination) in data.chunks(8).zip(out.chunks_mut(8)) {
        let read = |component| source.get(component).copied().unwrap_or(0);
        let compare = read(7);
        let record = [
            0x1234_5678,
            read(5),
            0x8765_4321,
            compare,
            read(4),
            if compare == 0 { read(6) } else { 0 },
            0,
            0,
        ];
        destination.copy_from_slice(&record[..destination.len()]);
    }
    out
}

fn compiled_variants() -> Vec<(&'static str, String)> {
    [
        ("default", CompileOptions::default()),
        (
            "fold and CSE",
            CompileOptions {
                fold_constants: true,
                eliminate_common_subexpressions: true,
            },
        ),
    ]
    .into_iter()
    .map(|(label, options)| {
        let shader = compile_with(Gfx1030, MIXED, options).expect(label);
        assert_eq!(
            shader.compute_output,
            Some(ComputeOutputMemory::SharedIndexed)
        );
        (label, shader.msl)
    })
    .collect()
}

#[test]
fn mixed_shared_buffer_edges_match_both_cpu_references() {
    let variants = compiled_variants();
    assert_eq!(variants.len(), 2);
    for len in LENGTHS {
        for phase in 0..2 {
            let data = input(len, phase);
            let expected = expected(&data);
            assert_eq!(
                xenora_ref::execute(MIXED, &data).unwrap(),
                expected,
                "production: len={len}, phase={phase}"
            );
            assert_eq!(
                independent_ref::execute(MIXED, &data).unwrap(),
                expected,
                "independent: len={len}, phase={phase}"
            );
        }
    }
}

#[test]
#[ignore = "requires native Metal with API and shader validation"]
fn mixed_shared_buffer_edges_match_native_metal() {
    assert_eq!(std::env::var("MTL_DEBUG_LAYER").as_deref(), Ok("1"));
    assert_eq!(std::env::var("MTL_SHADER_VALIDATION").as_deref(), Ok("1"));
    let gpu = NativeCompute::new().expect("native Metal device");
    for (label, msl) in compiled_variants() {
        for len in LENGTHS {
            for phase in 0..2 {
                let data = input(len, phase);
                let actual = gpu.run_words_zeroed(&msl, ENTRY_POINT, &data).unwrap();
                assert_eq!(actual, expected(&data), "{label}: len={len}, phase={phase}");
            }
        }
    }
}
