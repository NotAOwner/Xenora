// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(all(feature = "gpu-tests", target_arch = "aarch64", target_os = "macos"))]

use xenora_metal::NativeCompute;
use xenora_ref::guest_compute::{Dispatch, execute};
use xenora_shader::{Architecture, compile_guest_compute};

const CODE: &[u8] = include_bytes!("../../../fixtures/rdna2/guest-compute-dispatch.bin");

fn dispatch(width: u32, counts: [u32; 3], iterations: u32) -> Dispatch {
    let groups = counts.iter().product::<u32>() as usize;
    let lanes = groups * width as usize;
    Dispatch {
        thread_group_count: counts,
        group_width: width,
        cbv: vec![iterations],
        srv: std::array::from_fn(|slot| {
            (0..lanes)
                .map(|lane| {
                    (slot as u32 + 1)
                        .wrapping_mul(lane as u32 + 7)
                        .wrapping_add(0xffff_f020)
                })
                .collect()
        }),
        uav: [
            vec![0x3333; lanes],
            (0..groups).map(|group| group as u32 + 13).collect(),
            vec![0x7777; lanes],
            vec![123u32],
        ],
    }
}

// Derive expected values from the input construction and the assembly's
// uniform repetition, independent of either instruction implementation.
fn expected(dispatch: &Dispatch) -> [Vec<u32>; 4] {
    let width = dispatch.group_width as usize;
    let iter = dispatch.cbv[0];
    let individual: Vec<_> = (0..dispatch.srv[0].len())
        .map(|i| {
            (0..4)
                .map(|slot| dispatch.srv[slot][i])
                .fold(0u32, u32::wrapping_add)
                .wrapping_mul(iter)
        })
        .collect();
    let sums: Vec<_> = individual
        .chunks_exact(width)
        .map(|group| group.iter().copied().fold(0u32, u32::wrapping_add))
        .collect();
    let global = sums.iter().copied().fold(0u32, u32::wrapping_add);
    [
        sums.iter()
            .flat_map(|&sum| std::iter::repeat_n(sum, width))
            .collect(),
        sums.iter()
            .zip(&dispatch.uav[1])
            .map(|(&sum, &initial)| sum.wrapping_add(initial))
            .collect(),
        individual,
        vec![global.wrapping_add(dispatch.uav[3][0])],
    ]
}

#[test]
fn native_group_dispatch_matches_independent_sums_and_cpu_reference() {
    let gpu = NativeCompute::new().expect("native Apple Silicon Metal");
    let shader = compile_guest_compute(Architecture::Gfx1030, CODE).expect("compile group shader");
    for (width, shape, iterations) in [
        (32, [3, 1, 2], 1),
        (64, [2, 2, 2], 3),
        (128, [2, 2, 1], 17),
        (256, [2, 1, 2], 64),
    ] {
        let mut dispatch = dispatch(width, shape, iterations);
        // A second invocation starts from the newly returned UAV contents.
        for _ in 0..2 {
            let expected = expected(&dispatch);
            let reference = execute(CODE, &dispatch).expect("run independent reference");
            assert_eq!(reference, expected, "CPU width {width}");
            let native = gpu
                .run_guest_dispatch(&shader.msl, &dispatch)
                .expect("native group execution");
            assert_eq!(native, expected, "Metal width {width}");
            dispatch.uav = native;
        }
    }
}

#[test]
fn invalid_native_dimensions_and_checked_faults_are_refused() {
    let gpu = NativeCompute::new().unwrap();
    let shader = compile_guest_compute(Architecture::Gfx1030, CODE).unwrap();
    let original = dispatch(64, [2, 1, 1], 3);
    let mut bad = original.clone();
    bad.group_width = 33;
    assert!(gpu.run_guest_dispatch(&shader.msl, &bad).is_err());

    let mut bad = original.clone();
    bad.thread_group_count = [0, 1, 1];
    assert!(gpu.run_guest_dispatch(&shader.msl, &bad).is_err());

    // The MSL bounds check observes a dynamic lane index that exceeds t0.
    for input in [vec![], vec![7]] {
        let mut bad = original.clone();
        bad.srv[0] = input;
        assert!(execute(CODE, &bad).is_err());
        assert!(gpu.run_guest_dispatch(&shader.msl, &bad).is_err());
    }
    for count in [0, 65] {
        let mut bad = original.clone();
        bad.cbv[0] = count;
        assert!(execute(CODE, &bad).is_err());
        assert!(gpu.run_guest_dispatch(&shader.msl, &bad).is_err());
    }
    let mut bad = original.clone();
    bad.uav[0].truncate(1);
    assert!(execute(CODE, &bad).is_err());
    assert!(gpu.run_guest_dispatch(&shader.msl, &bad).is_err());

    // A rejected request cannot poison the context or the next submission.
    assert_eq!(
        gpu.run_guest_dispatch(&shader.msl, &original).unwrap(),
        expected(&original)
    );
}

#[test]
fn group_barriers_cover_ordinary_lds_writes_and_atomic_loop_across_waves() {
    const LDS_CODE: &[u8] = include_bytes!("../../../fixtures/rdna2/guest-compute-lds.bin");
    let gpu = NativeCompute::new().unwrap();
    let shader = compile_guest_compute(Architecture::Gfx1030, LDS_CODE).unwrap();
    for width in [32, 64, 256] {
        let lanes = 4 * width as usize;
        let dispatch = Dispatch {
            thread_group_count: [2, 1, 2],
            group_width: width,
            cbv: vec![3],
            srv: [
                (0..lanes as u32).map(|i| 11 + i).collect(),
                vec![],
                vec![],
                vec![],
            ],
            uav: [vec![0; lanes], vec![5], vec![], vec![]],
        };
        // Each local-index store puts lane zero's value at LDS word zero.
        // Every lane adds one three times, so group word zero gains 3*width.
        let groups: Vec<u32> = (0..4).map(|g| 11 + width * g + 3 * width).collect();
        let expected = [
            groups
                .iter()
                .flat_map(|&v| std::iter::repeat_n(v, width as usize))
                .collect(),
            vec![5 + width * groups.iter().sum::<u32>()],
            vec![],
            vec![],
        ];
        assert_eq!(execute(LDS_CODE, &dispatch).unwrap(), expected);
        assert_eq!(
            gpu.run_guest_dispatch(&shader.msl, &dispatch).unwrap(),
            expected
        );
    }
}
