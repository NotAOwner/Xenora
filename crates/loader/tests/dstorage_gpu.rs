// SPDX-License-Identifier: GPL-3.0-or-later

//! Original PE32+ witness for DirectStorage GDeflate streaming into
//! `xenora_graphics.dll` resources: vertices and indices into a buffer
//! destination, one texture mip zero through a texture-region destination,
//! the remaining chain through a multiple-subresources destination, a fence
//! signal and an event FIFO-ordered behind the requests, and one translated
//! RDNA2 indexed draw consuming the streamed resources. The guest verifies
//! exact bytes and pixels itself and exits nonzero at the first failure, so
//! a zero exit is the whole witness.

use std::sync::Arc;
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup, run_synthetic_startup_interpreted_scheduled,
};
use xenora_loader::{ExitReason, ImportRegistry};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-dstorage-gpu.exe");
const IMAGE_BASE: u64 = 0x1_4000_0000;

#[derive(Clone, Copy)]
enum Engine {
    Interpreter,
    Dbt,
}

fn services() -> Arc<ServicesState> {
    Arc::new(ServicesState::new(Arc::new(MockClock::new(0))))
}

fn verify_guest(state: Arc<ServicesState>, engine: Engine) {
    let mut imports = ImportRegistry::new();
    register_standard_services(&mut imports, Arc::clone(&state));
    let layout = StartupLayout {
        image_base: IMAGE_BASE,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    };
    let outcome = match engine {
        Engine::Dbt => run_synthetic_startup(GUEST, layout, imports, 200_000),
        Engine::Interpreter => run_synthetic_startup_interpreted_scheduled(
            GUEST,
            layout,
            imports,
            Arc::clone(&state),
            200_000,
            128,
            |_| {},
        ),
    }
    .expect("start DirectStorage GPU guest");
    assert_eq!(outcome.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    if matches!(engine, Engine::Dbt) {
        assert!(outcome.dbt_metrics.dbt_dispatches > 0);
    }
}

#[test]
fn dstorage_gpu_witness_reference_under_both_cpu_engines() {
    verify_guest(services(), Engine::Dbt);
    verify_guest(services(), Engine::Interpreter);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn dstorage_gpu_witness_native_metal_under_both_cpu_engines() {
    use xenora_loader::graphics::{FenceOperation, GraphicsBackendId, GraphicsError, NativeFence};
    use xenora_metal::NativeCompute;
    use xenora_shader::{PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT};
    let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
    eprintln!("dstorage gpu witness on {}", gpu.device_name());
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
        let native = Arc::clone(&gpu);
        state
            .graphics
            .lock()
            .unwrap()
            .set_native_fence_factory(move |initial| {
                let fence = native
                    .new_render_fence(initial)
                    .map_err(|error| GraphicsError::BackendError(error.to_string()))?;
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
                    .map_err(|error| GraphicsError::BackendError(error.to_string()))
                });
                Ok(adapter)
            })
            .expect("native fence factory");
        verify_guest(Arc::clone(&state), engine);
        let graphics = state.graphics.lock().unwrap();
        let presentation = graphics.last_presentation.lock().unwrap();
        assert_eq!(presentation.backend, Some(GraphicsBackendId::MetalNative));
    }
}
