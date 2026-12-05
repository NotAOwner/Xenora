// SPDX-License-Identifier: GPL-3.0-or-later

//! Original PE32+ witness for the Media Foundation mfplat/mfreadwrite subset.
//!
//! The same authored image runs on the ARM64 dynamic binary translator and on
//! the x86-64 interpreter. It stages the original H.264+AAC fixture into the
//! synthetic VFS, opens IMFSourceReader instances by URL and byte stream,
//! verifies decoded video pixels inside the documented bounded H.264
//! tolerance, decodes the AAC audio track to PCM16 with energy conformance,
//! exercises duration, bounded seek, stream selection, media type contracts
//! and the negative URL/stream/shutdown cases.

use std::sync::Arc;
use xenora_loader::cpu::ExitReason;
use xenora_loader::imports::{ImportRegistry, ServiceStatus};
use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{
    StartupLayout, run_synthetic_startup_interpreted_scheduled, run_synthetic_startup_scheduled,
};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/guest-media-foundation.exe");
const INSTRUCTION_LIMIT: usize = 40_000_000;

fn layout() -> StartupLayout {
    StartupLayout {
        image_base: 0x1_4000_0000,
        stack_top: 0x2_0001_0000,
        tls_base: 0x3_0000_0000,
    }
}

fn new_state() -> (Arc<ServicesState>, ImportRegistry) {
    let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(&state));
    (state, registry)
}

#[test]
fn guest_media_foundation_exports_are_registered() {
    use xenora_loader::probe::{ProbeConfig, probe_pe_bytes};
    let probe = probe_pe_bytes(GUEST, &ProbeConfig::default()).expect("inspect the original PE");
    for (module, symbol) in [
        ("mfplat.dll", "MFStartup"),
        ("mfplat.dll", "MFCreateFile"),
        ("mfreadwrite.dll", "MFCreateSourceReaderFromURL"),
        ("mfreadwrite.dll", "MFCreateSourceReaderFromByteStream"),
    ] {
        let name = xenora_loader::import_table::ImportName::Name(symbol.to_owned());
        let import = probe
            .imports
            .iter()
            .find(|import| import.dll.eq_ignore_ascii_case(module) && import.import_name == name);
        if let Some(import) = import {
            assert_eq!(
                import.service_status,
                Some(ServiceStatus::Partial),
                "{module}!{symbol}"
            );
        } else {
            panic!("{module}!{symbol} not imported");
        }
    }
}

#[test]
fn guest_media_foundation_witness_runs_on_the_arm64_dbt() {
    let (state, registry) = new_state();
    let result = run_synthetic_startup_scheduled(
        GUEST,
        layout(),
        registry,
        Arc::clone(&state),
        INSTRUCTION_LIMIT,
        64,
        |_| {},
    )
    .expect("start the Media Foundation witness");
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    assert_eq!(state.open_handle_count(), 0);
    assert!(result.dbt_metrics.dbt_dispatches > 0);
}

#[test]
fn guest_media_foundation_witness_runs_on_the_interpreter() {
    let (state, registry) = new_state();
    let result = run_synthetic_startup_interpreted_scheduled(
        GUEST,
        layout(),
        registry,
        Arc::clone(&state),
        INSTRUCTION_LIMIT,
        64,
        |_| {},
    )
    .expect("start the Media Foundation witness");
    assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
    assert_eq!(state.exit_status(), Some(0));
    assert_eq!(state.open_handle_count(), 0);
}

#[cfg(feature = "gpu-tests")]
#[test]
fn guest_media_foundation_witness_native_metal_under_both_cpu_engines() {
    use xenora_loader::graphics::dxgi::DxgiPresentRequest;
    use xenora_loader::graphics::{FenceOperation, GraphicsBackendId, GraphicsError, NativeFence};
    use xenora_metal::{NativeCompute, presentation::MetalGuestPresenter};
    use xenora_shader::{PIXEL_ENTRY_POINT, VERTEX_ENTRY_POINT};
    let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
    eprintln!("media foundation witness on {}", gpu.device_name());
    for interpreted in [false, true] {
        let state = Arc::new(ServicesState::new(Arc::new(MockClock::new(0))));
        let mut registry = ImportRegistry::new();
        register_standard_services(&mut registry, Arc::clone(&state));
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
        let presenter = MetalGuestPresenter::new(Arc::clone(&gpu)).expect("native guest presenter");
        state
            .graphics
            .lock()
            .unwrap()
            .set_dxgi_present_backend(move |request| {
                match request {
                    DxgiPresentRequest::Present(frame) => presenter
                        .present(frame.swapchain, frame.width, frame.height, &frame.pixels)
                        .map(Some),
                    DxgiPresentRequest::Release(chain) => presenter.release(chain).map(|()| None),
                }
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
        let result = if interpreted {
            run_synthetic_startup_interpreted_scheduled(
                GUEST,
                layout(),
                registry,
                Arc::clone(&state),
                INSTRUCTION_LIMIT,
                64,
                |_| {},
            )
            .expect("start the Media Foundation witness")
        } else {
            run_synthetic_startup_scheduled(
                GUEST,
                layout(),
                registry,
                Arc::clone(&state),
                INSTRUCTION_LIMIT,
                64,
                |_| {},
            )
            .expect("start the Media Foundation witness")
        };
        assert_eq!(result.execution.exit_reason, ExitReason::ProcessExit(0));
        assert_eq!(state.exit_status(), Some(0));
        let graphics = state.graphics.lock().unwrap();
        let presentation = graphics.last_presentation.lock().unwrap();
        assert_eq!(presentation.backend, Some(GraphicsBackendId::MetalNative));
    }
}
