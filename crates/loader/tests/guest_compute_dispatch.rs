// SPDX-License-Identifier: GPL-3.0-or-later

//! The original guest PE embeds a genuine gfx1030 kernel, records two compute
//! dispatches and returns all four UAV ranges in its .compute section.

use std::sync::Arc;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup, run_synthetic_startup_interpreted_scheduled,
};
use xenora_loader::{ExitReason, ImportRegistry};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-compute-dispatch.exe");
const IMAGE_BASE: u64 = 0x1_4000_0000;
const WIDTH: usize = 64;
const GROUPS: usize = 8;
const LANES: usize = WIDTH * GROUPS;
const REPORT_WORDS: usize = 4 + LANES * 2 + GROUPS + 1;

fn expected_report() -> Vec<u32> {
    // Independent arithmetic for the four input streams in the C fixture.
    let per_lane: Vec<_> = (0..LANES as u32)
        .map(|i| {
            (i + 1)
                .wrapping_add(i * 2 + 3)
                .wrapping_add(i ^ 0x55)
                .wrapping_add(0xfffffff0 + (i & 7))
                .wrapping_mul(3)
        })
        .collect();
    let sums: Vec<_> = per_lane
        .as_chunks::<WIDTH>()
        .0
        .iter()
        .map(|group| group.iter().copied().fold(0, u32::wrapping_add))
        .collect();
    let mut expected = vec![0x4350_5531, 2, WIDTH as u32, GROUPS as u32];
    for &sum in &sums {
        expected.extend(std::iter::repeat_n(sum, WIDTH));
    }
    expected.extend(
        sums.iter()
            .enumerate()
            .map(|(group, &sum)| sum.wrapping_mul(2).wrapping_add(100 + group as u32)),
    );
    expected.extend(per_lane);
    expected.push(
        sums.into_iter()
            .fold(0, u32::wrapping_add)
            .wrapping_mul(2)
            .wrapping_add(123456),
    );
    assert_eq!(expected.len(), REPORT_WORDS);
    expected
}

fn services() -> Arc<ServicesState> {
    Arc::new(ServicesState::new(Arc::new(MockClock::new(0))))
}

fn run_guest(state: Arc<ServicesState>, interpreter: bool) -> Vec<u32> {
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let layout = StartupLayout {
        image_base: IMAGE_BASE,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let result = if interpreter {
        run_synthetic_startup_interpreted_scheduled(
            GUEST,
            layout,
            imports,
            state,
            10_000_000,
            64,
            |_| {},
        )
    } else {
        run_synthetic_startup(GUEST, layout, imports, 10_000_000)
    }
    .expect("start original compute guest");
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    let section = result
        .image
        .pe
        .sections
        .iter()
        .find(|section| section.name == ".compute")
        .expect("compute report section");
    let mut bytes = vec![0; REPORT_WORDS * 4];
    result
        .image
        .memory
        .read_bytes(IMAGE_BASE + u64::from(section.virtual_address), &mut bytes)
        .expect("read all four UAV reports from guest memory");
    let words: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect();
    assert_eq!(words, expected_report());
    words
}

#[test]
fn original_pe_compute_dispatch_matches_reference_on_both_cpu_engines() {
    let a = run_guest(services(), true);
    assert_eq!(a, run_guest(services(), false));
}

#[cfg(all(feature = "gpu-tests", target_arch = "aarch64", target_os = "macos"))]
#[test]
fn original_pe_compute_dispatch_matches_reference_and_native_metal() {
    use xenora_loader::graphics::{FenceOperation, GraphicsError, NativeFence};
    use xenora_metal::NativeCompute;
    let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
    let state = services();
    {
        let mut graphics = state.graphics.lock().unwrap();
        graphics.set_require_metal_without_backend();
        let fences = Arc::clone(&gpu);
        graphics
            .set_native_fence_factory(move |initial| {
                let failed = |error: xenora_metal::MetalError| {
                    GraphicsError::BackendError(error.to_string())
                };
                let fence = fences.new_render_fence(initial).map_err(failed)?;
                let adapter: NativeFence = Box::new(move |operation| {
                    match operation {
                        FenceOperation::CompletedValue => fence.completed_value(),
                        FenceOperation::Signal(value) => fence.signal(value),
                        FenceOperation::QueueWait { value, timeout } => {
                            fence.queue_wait(value, timeout)
                        }
                        FenceOperation::HostWait { value, timeout } => {
                            fence.host_wait(value, timeout)
                        }
                    }
                    .map_err(failed)
                });
                Ok(adapter)
            })
            .expect("native fence factory");
        graphics.set_metal_compute_backend(move |source, dispatch| {
            gpu.run_guest_dispatch(source, dispatch)
                .map_err(|error| GraphicsError::BackendError(error.to_string()))
        });
    }
    let native = run_guest(state, false);
    let reference = run_guest(services(), false);
    assert_eq!(native, reference);
}
