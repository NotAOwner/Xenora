// SPDX-License-Identifier: GPL-3.0-or-later

//! Original PE32+ witness for two translated indexed passes over persistent
//! RGBA8 color, D32_FLOAT depth and eight-bit stencil planes.

use std::sync::Arc;
use xenora_loader::graphics::GraphicsBackendId;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup, run_synthetic_startup_interpreted_scheduled,
};
use xenora_loader::{ExitReason, ImportRegistry};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-translated-mrt.exe");
const IMAGE_BASE: u64 = 0x1_4000_0000;
const PIXELS: usize = 12;
const FRAME_BYTES: usize = PIXELS * 4;
const REPORT_BYTES: usize = 16 + 5 * FRAME_BYTES + PIXELS;

#[derive(Clone, Copy)]
enum Engine {
    Interpreter,
    Dbt,
}

fn expected_report(backend: u32) -> [u8; REPORT_BYTES] {
    let mut result = [0; REPORT_BYTES];
    for (word, value) in result[..16]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip([backend, 4, 3, 2])
    {
        *word = value.to_le_bytes();
    }
    for y in 0..3 {
        for x in 0..4 {
            let pixel = y * 4 + x;
            let covered_by_first = x < 2;
            let covered_by_second = x == 1 && y < 2;
            let (colors, depth, stencil): ([[u8; 4]; 4], f32, u8) = if covered_by_second {
                (
                    [
                        [85, 0, 170, 255],
                        [255, 0, 255, 255],
                        [255, 255, 0, 255],
                        [255, 255, 255, 255],
                    ],
                    0.5,
                    4,
                )
            } else if covered_by_first {
                (
                    [
                        [0, 0, 255, 255],
                        [255, 0, 0, 255],
                        [0, 255, 0, 255],
                        [0, 0, 0, 255],
                    ],
                    0.75,
                    3,
                )
            } else {
                (
                    [
                        [0, 0, 0, 255],
                        [0, 0, 0, 255],
                        [0, 255, 0, 255],
                        [0, 0, 0, 255],
                    ],
                    1.0,
                    0,
                )
            };
            for (attachment, color) in colors.iter().enumerate() {
                let at = 16 + attachment * FRAME_BYTES + pixel * 4;
                result[at..at + 4].copy_from_slice(color);
            }
            let at = 16 + 4 * FRAME_BYTES + pixel * 4;
            result[at..at + 4].copy_from_slice(&depth.to_le_bytes());
            result[16 + 5 * FRAME_BYTES + pixel] = stencil;
        }
    }
    result
}

fn services() -> Arc<ServicesState> {
    Arc::new(ServicesState::new(Arc::new(MockClock::new(0))))
}

fn verify_guest(
    state: Arc<ServicesState>,
    engine: Engine,
    backend: GraphicsBackendId,
) -> [u8; REPORT_BYTES] {
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let layout = StartupLayout {
        image_base: IMAGE_BASE,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let outcome = match engine {
        Engine::Dbt => run_synthetic_startup(GUEST, layout, imports, 150_000),
        Engine::Interpreter => run_synthetic_startup_interpreted_scheduled(
            GUEST,
            layout,
            imports,
            Arc::clone(&state),
            150_000,
            128,
            |_| {},
        ),
    }
    .expect("start original translated graphics guest");
    assert_eq!(outcome.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    if matches!(engine, Engine::Dbt) {
        assert!(outcome.dbt_metrics.dbt_dispatches > 0);
    }
    let section = outcome
        .image
        .pe
        .sections
        .iter()
        .find(|section| section.name == ".mrt")
        .expect("guest attachment report");
    let mut result = [0; REPORT_BYTES];
    outcome
        .image
        .memory
        .read_bytes(IMAGE_BASE + u64::from(section.virtual_address), &mut result)
        .expect("read exact guest attachment bytes");
    let backend_word = match backend {
        GraphicsBackendId::SoftwareReference => 0,
        GraphicsBackendId::MetalNative => 1,
    };
    assert_eq!(result, expected_report(backend_word));
    let graphics = state.graphics.lock().unwrap();
    let presentation = graphics.last_presentation.lock().unwrap();
    assert_eq!(presentation.backend, Some(backend));
    assert_eq!(presentation.draw_count, 2);
    assert_eq!(presentation.pixels, result[16..16 + FRAME_BYTES]);
    result
}

#[test]
fn translated_guest_mrt_reference_under_both_cpu_engines() {
    let dbt = verify_guest(
        services(),
        Engine::Dbt,
        GraphicsBackendId::SoftwareReference,
    );
    let interpreted = verify_guest(
        services(),
        Engine::Interpreter,
        GraphicsBackendId::SoftwareReference,
    );
    assert_eq!(dbt, interpreted);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn translated_guest_mrt_native_under_both_cpu_engines() {
    use xenora_loader::graphics::GraphicsError;
    use xenora_metal::NativeCompute;
    use xenora_shader::{PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT};
    let reference = verify_guest(
        services(),
        Engine::Dbt,
        GraphicsBackendId::SoftwareReference,
    );
    let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
    eprintln!("translated guest MRT on {}", gpu.device_name());
    for engine in [Engine::Dbt, Engine::Interpreter] {
        let state = services();
        let native = Arc::clone(&gpu);
        state
            .graphics
            .lock()
            .unwrap()
            .set_metal_translated_pass_backend(move |pass| {
                native
                    .render_translated_draw(
                        pass.msl,
                        [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT],
                        &pass.draw,
                        pass.vertex_constant_buffer_bytes,
                        pass.fragment_constant_buffer_bytes,
                        pass.writes_depth,
                    )
                    .map_err(|error| GraphicsError::BackendError(error.to_string()))
            });
        let result = verify_guest(state, engine, GraphicsBackendId::MetalNative);
        assert_eq!(
            &result[4..],
            &reference[4..],
            "all attachments and frame dimensions must agree"
        );
    }
}
