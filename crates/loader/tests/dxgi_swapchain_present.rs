// SPDX-License-Identifier: GPL-3.0-or-later

//! Six explicitly presented images from an original compiled PE32+ guest,
//! including a blocked resize and a successful resize after final release.

use std::sync::Arc;
use xenora_loader::graphics::GraphicsBackendId;
use xenora_loader::graphics::dxgi::DxgiPresentedFrame;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup_interpreted_scheduled, run_synthetic_startup_scheduled,
};
use xenora_loader::{ExitReason, ImportRegistry};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-dxgi-present.exe");

#[derive(Clone, Copy)]
enum Engine {
    Interpreter,
    Dbt,
}

fn services() -> Arc<ServicesState> {
    Arc::new(ServicesState::new(Arc::new(MockClock::new(0))))
}

fn verify_guest(
    state: Arc<ServicesState>,
    engine: Engine,
    backend: GraphicsBackendId,
) -> Vec<DxgiPresentedFrame> {
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let layout = StartupLayout {
        image_base: 0x1_4000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let outcome = match engine {
        Engine::Dbt => run_synthetic_startup_scheduled(
            GUEST,
            layout,
            imports,
            Arc::clone(&state),
            2_000_000,
            128,
            |_| {},
        ),
        Engine::Interpreter => run_synthetic_startup_interpreted_scheduled(
            GUEST,
            layout,
            imports,
            Arc::clone(&state),
            2_000_000,
            128,
            |_| {},
        ),
    }
    .expect("start original DXGI guest");
    assert_eq!(outcome.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    if matches!(engine, Engine::Dbt) {
        assert!(outcome.dbt_metrics.dbt_dispatches > 0);
    }
    let graphics = state.graphics.lock().unwrap();
    assert_eq!(graphics.dxgi_total_presented_frames(), 6);
    {
        let last = graphics.last_presentation.lock().unwrap();
        assert_eq!(
            last.frame_index, 6,
            "render commands must not publish before Present"
        );
        assert_eq!(last.draw_count, 1);
    }
    let frames = graphics.dxgi_presented_frames();
    assert_eq!(frames.len(), 6);
    // Analytic expected images: clip-space x from -1 to 0 covers the
    // left half of each viewport. The fragment CBV contains the six exact
    // binary RGB patterns listed here; the remaining pixels are opaque black.
    let colors = [
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [255, 255, 0, 255],
        [0, 0, 255, 255],
        [255, 0, 255, 255],
        [0, 255, 255, 255],
    ];
    for (index, frame) in frames.iter().enumerate() {
        let (width, height) = if index == 5 { (160, 120) } else { (128, 96) };
        assert_eq!(frame.sequence, index as u64 + 1);
        assert_eq!(frame.swapchain, frames[0].swapchain);
        assert_eq!((frame.width, frame.height), (width, height));
        assert_eq!(frame.format, if index == 5 { 87 } else { 28 });
        assert_eq!(frame.backend, backend);
        assert_eq!(frame.pixels.len(), (width * height * 4) as usize);
        for (pixel, actual) in frame.pixels.as_chunks::<4>().0.iter().enumerate() {
            let x = pixel % width as usize;
            let expected = if x < width as usize / 2 {
                colors[index]
            } else {
                [0, 0, 0, 255]
            };
            assert_eq!(*actual, expected, "frame {}, pixel {}", index + 1, pixel);
        }
    }
    frames.iter().cloned().collect()
}

#[test]
fn six_presented_images_match_analytic_pixels_on_both_cpu_engines() {
    let dbt = verify_guest(
        services(),
        Engine::Dbt,
        GraphicsBackendId::SoftwareReference,
    );
    let interpreter = verify_guest(
        services(),
        Engine::Interpreter,
        GraphicsBackendId::SoftwareReference,
    );
    for (left, right) in dbt.iter().zip(interpreter) {
        assert_eq!(left.pixels, right.pixels);
    }
}

#[cfg(feature = "gpu-tests")]
#[test]
fn six_native_metal_presented_images_match_analytic_pixels() {
    use xenora_loader::graphics::GraphicsError;
    use xenora_loader::graphics::dxgi::DxgiPresentRequest;
    use xenora_metal::{NativeCompute, presentation::MetalGuestPresenter};
    use xenora_shader::{PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT};

    let state = services();
    let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
    let presenter = MetalGuestPresenter::new(Arc::clone(&gpu)).expect("native guest presenter");
    eprintln!("DXGI witness on {}", gpu.device_name());
    {
        let mut graphics = state.graphics.lock().unwrap();
        graphics.set_metal_translated_pass_backend(move |pass| {
            gpu.render_translated_draw(
                pass.msl,
                [VERTEX_ENTRY_POINT, PIXEL_ENTRY_POINT],
                &pass.draw,
                pass.vertex_constant_buffer_bytes,
                pass.fragment_constant_buffer_bytes,
                pass.writes_depth,
            )
            .map_err(|error| GraphicsError::BackendError(error.to_string()))
        });
        graphics.set_dxgi_present_backend(move |request| {
            match request {
                DxgiPresentRequest::Present(frame) => presenter
                    .present(frame.swapchain, frame.width, frame.height, &frame.pixels)
                    .map(Some),
                DxgiPresentRequest::Release(chain) => presenter.release(chain).map(|()| None),
            }
            .map_err(|error| GraphicsError::BackendError(error.to_string()))
        });
    }
    verify_guest(state, Engine::Dbt, GraphicsBackendId::MetalNative);
}
