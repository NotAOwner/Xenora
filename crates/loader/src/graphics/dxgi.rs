// SPDX-License-Identifier: GPL-3.0-or-later

//! Bounded swapchain resource ownership and explicit presentation.
//!
//! The synthetic render path stores logical RGBA8 pixels for both RGBA8 and
//! BGRA8 swapchain formats. Only the observable presentation backend converts
//! or uploads this canonical image; no guest receives a host pointer.

use super::{
    CommandListType, DXGI_FORMAT_R8G8B8A8_UNORM, GraphicsBackendId, GraphicsContext, GraphicsError,
    GraphicsHandle, MAX_TEXTURE_DIMENSION, ResourceStates, TextureFormat,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
pub const MAX_DXGI_BACK_BUFFERS: usize = 96;
pub const MAX_DXGI_CAPTURED_FRAMES: usize = 16;

/// One explicitly presented, tightly packed logical RGBA8 frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DxgiPresentedFrame {
    pub swapchain: u64,
    pub sequence: u64,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub pixels: Vec<u8>,
    pub backend: GraphicsBackendId,
}

/// Native presentation consumes and reads back an actual native texture.
/// Release drops a swapchain's presenter after its synchronous submissions.
pub enum DxgiPresentRequest<'a> {
    Present(&'a DxgiPresentedFrame),
    Release(u64),
}

type SharedDxgiPresenter = Arc<
    dyn for<'a> Fn(DxgiPresentRequest<'a>) -> Result<Option<Vec<u8>>, GraphicsError> + Send + Sync,
>;

#[derive(Default)]
pub(super) struct DxgiGraphicsState {
    owned: HashMap<GraphicsHandle, GraphicsHandle>,
    aliases: HashMap<u64, GraphicsHandle>,
    draw_counts: HashMap<GraphicsHandle, usize>,
    frames: VecDeque<DxgiPresentedFrame>,
    total: u64,
    backend: Option<SharedDxgiPresenter>,
    backend_error: Option<String>,
}

impl DxgiGraphicsState {
    pub(super) fn owns_resource(&self, resource: GraphicsHandle) -> bool {
        self.owned.contains_key(&resource)
    }

    pub(super) fn owns_queue(&self, queue: GraphicsHandle) -> bool {
        self.owned.values().any(|owner| *owner == queue)
    }

    pub(super) fn record_draws(&mut self, resource: GraphicsHandle, draw_count: usize) {
        self.draw_counts.insert(resource, draw_count);
    }
}

impl GraphicsContext {
    pub fn set_dxgi_present_backend<F>(&mut self, backend: F)
    where
        F: for<'a> Fn(DxgiPresentRequest<'a>) -> Result<Option<Vec<u8>>, GraphicsError>
            + Send
            + Sync
            + 'static,
    {
        self.dxgi.backend = Some(Arc::new(backend));
        self.dxgi.backend_error = None;
        self.backend_id = GraphicsBackendId::MetalNative;
    }

    pub fn dxgi_presented_frames(&self) -> &VecDeque<DxgiPresentedFrame> {
        &self.dxgi.frames
    }

    pub fn dxgi_total_presented_frames(&self) -> u64 {
        self.dxgi.total
    }

    pub(super) fn clear_dxgi_present_backend(&mut self) {
        self.dxgi.backend = None;
        self.dxgi.backend_error = None;
    }

    pub(crate) fn dxgi_validate_queue(&self, queue: GraphicsHandle) -> Result<(), GraphicsError> {
        let queue = self
            .queues
            .get(&queue)
            .ok_or(GraphicsError::InvalidQueueHandle)?;
        if queue.list_type != CommandListType::Direct || !self.devices.contains_key(&queue.device) {
            return Err(GraphicsError::InvalidDescriptor);
        }
        Ok(())
    }

    fn dxgi_allocate_back_buffers(
        &mut self,
        queue: GraphicsHandle,
        width: u32,
        height: u32,
        count: u32,
        format: u32,
        replaced: usize,
    ) -> Result<Vec<GraphicsHandle>, GraphicsError> {
        self.dxgi_validate_queue(queue)?;
        if !(1..=MAX_TEXTURE_DIMENSION).contains(&width)
            || !(1..=MAX_TEXTURE_DIMENSION).contains(&height)
            || !(2..=3).contains(&count)
            || !matches!(
                format,
                DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM
            )
            || self.dxgi.owned.len() - replaced + count as usize > MAX_DXGI_BACK_BUFFERS
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let device = self.queues[&queue].device;
        let mut buffers = Vec::with_capacity(count as usize);
        for _ in 0..count {
            // The existing reference and native translated render paths share
            // a canonical RGBA8 resource representation for logical colors.
            match self.create_committed_texture2d(
                device,
                width,
                height,
                DXGI_FORMAT_R8G8B8A8_UNORM,
                ResourceStates::RENDER_TARGET,
                None,
            ) {
                Ok(buffer) => buffers.push(buffer),
                Err(error) => {
                    for buffer in buffers {
                        self.resources.remove(&buffer);
                    }
                    return Err(error);
                }
            }
        }
        for buffer in &buffers {
            self.dxgi.owned.insert(*buffer, queue);
        }
        Ok(buffers)
    }

    pub(crate) fn dxgi_create_back_buffers(
        &mut self,
        queue: GraphicsHandle,
        width: u32,
        height: u32,
        count: u32,
        format: u32,
    ) -> Result<Vec<GraphicsHandle>, GraphicsError> {
        self.dxgi_allocate_back_buffers(queue, width, height, count, format, 0)
    }

    pub(crate) fn dxgi_resize_back_buffers(
        &mut self,
        queue: GraphicsHandle,
        old: &[GraphicsHandle],
        width: u32,
        height: u32,
        count: u32,
        format: u32,
    ) -> Result<Vec<GraphicsHandle>, GraphicsError> {
        // A recorded list retains an indirect reference until it is destroyed.
        // Direct COM view references are represented by the live alias table.
        if !(2..=3).contains(&old.len())
            || old.iter().enumerate().any(|(index, buffer)| {
                self.dxgi.owned.get(buffer) != Some(&queue)
                    || !self.resources.contains_key(buffer)
                    || old[..index].contains(buffer)
                    || self.dxgi.aliases.values().any(|alias| alias == buffer)
                    || self.command_lists.values().any(|list| {
                        list.commands
                            .iter()
                            .any(|command| Self::command_references_resource(command, *buffer))
                    })
            })
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        // Validate and allocate the replacement first. A failed resize leaves
        // all old resources and their contents intact.
        let buffers =
            self.dxgi_allocate_back_buffers(queue, width, height, count, format, old.len())?;
        self.dxgi_destroy_back_buffers(queue, old, None);
        Ok(buffers)
    }

    pub(crate) fn dxgi_destroy_back_buffers(
        &mut self,
        queue: GraphicsHandle,
        buffers: &[GraphicsHandle],
        swapchain: Option<u64>,
    ) {
        for buffer in buffers {
            if self.dxgi.owned.get(buffer) == Some(&queue) {
                self.dxgi.aliases.retain(|_, alias| alias != buffer);
                self.dxgi.owned.remove(buffer);
                self.dxgi.draw_counts.remove(buffer);
                self.resources.remove(buffer);
            }
        }
        if let Some(swapchain) = swapchain
            && let Some(backend) = &self.dxgi.backend
        {
            match backend(DxgiPresentRequest::Release(swapchain)) {
                Ok(None) => {}
                Ok(Some(_)) => {
                    self.dxgi.backend_error =
                        Some("native presentation release returned pixels".into())
                }
                Err(error) => self.dxgi.backend_error = Some(error.to_string()),
            }
        }
    }

    pub(crate) fn dxgi_bind_surface_alias(
        &mut self,
        address: u64,
        buffer: GraphicsHandle,
    ) -> Result<(), GraphicsError> {
        if address == 0
            || !self.dxgi.owns_resource(buffer)
            || self.dxgi.aliases.contains_key(&address)
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        self.dxgi.aliases.insert(address, buffer);
        Ok(())
    }

    pub(crate) fn dxgi_unbind_surface_alias(&mut self, address: u64) {
        self.dxgi.aliases.remove(&address);
    }

    /// Preserve the old synthetic resource handle and admit only live DXGI
    /// surface identities obtained through GetBuffer.
    pub(super) fn resolve_dxgi_buffer_handle(&self, handle: GraphicsHandle) -> GraphicsHandle {
        self.dxgi
            .aliases
            .get(&handle.to_u64())
            .copied()
            .unwrap_or(handle)
    }

    /// Replace the canonical pixels of a swapchain back buffer resolved
    /// from a live DXGI surface guest address. This is the Direct2D
    /// interop path: a sibling service rasterizes into a staging image
    /// and flushes the exact frame here; `Present` then picks it up like
    /// any rendered content. The write is bounded to the exact frame
    /// extent and refuses anything but an owned back buffer in a
    /// presentable state.
    /// Read-only extent query for a live DXGI surface guest address,
    /// resolving swapchain back-buffer aliases. Returns `None` for foreign
    /// or released surfaces.
    pub fn dxgi_surface_extent(&self, surface_address: u64) -> Option<(u32, u32)> {
        let buffer = self.dxgi.aliases.get(&surface_address).copied()?;
        let resource = self.resources.get(&buffer)?;
        Some((resource.desc.width as u32, resource.desc.height))
    }

    /// Read canonical RGBA8 pixels for a live surface alias.
    pub fn dxgi_read_surface_frame(&self, surface_address: u64) -> Result<Vec<u8>, GraphicsError> {
        let buffer = self
            .dxgi
            .aliases
            .get(&surface_address)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        let resource = self
            .resources
            .get(buffer)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if !self.dxgi.owned.contains_key(buffer)
            || resource.texture_format != Some(TextureFormat::Rgba8Unorm)
            || !matches!(
                resource.state,
                ResourceStates::COMMON | ResourceStates::RENDER_TARGET
            )
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        Ok(resource.data.clone())
    }

    pub fn dxgi_write_surface_frame(
        &mut self,
        surface_address: u64,
        pixels: &[u8],
    ) -> Result<(u32, u32), GraphicsError> {
        let buffer = self
            .dxgi
            .aliases
            .get(&surface_address)
            .copied()
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if !self.dxgi.owned.contains_key(&buffer) {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let resource = self
            .resources
            .get_mut(&buffer)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if !matches!(
            resource.state,
            ResourceStates::COMMON | ResourceStates::RENDER_TARGET
        ) || resource.texture_format != Some(TextureFormat::Rgba8Unorm)
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        if resource.data.len() != pixels.len() {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let extent = (resource.desc.width as u32, resource.desc.height);
        resource.data.copy_from_slice(pixels);
        Ok(extent)
    }

    pub(crate) fn dxgi_validate_present(
        &self,
        queue: GraphicsHandle,
        buffer: GraphicsHandle,
        format: u32,
    ) -> Result<(), GraphicsError> {
        self.dxgi_validate_queue(queue)?;
        if self.dxgi.owned.get(&buffer) != Some(&queue)
            || !matches!(
                format,
                DXGI_FORMAT_R8G8B8A8_UNORM | DXGI_FORMAT_B8G8R8A8_UNORM
            )
        {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let resource = self
            .resources
            .get(&buffer)
            .ok_or(GraphicsError::InvalidResourceHandle)?;
        if !matches!(
            resource.state,
            ResourceStates::COMMON | ResourceStates::RENDER_TARGET
        ) || resource.texture_format != Some(TextureFormat::Rgba8Unorm)
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        if resource.data.len() != resource.desc.width as usize * resource.desc.height as usize * 4 {
            return Err(GraphicsError::InvalidDescriptor);
        }
        Ok(())
    }

    /// D3D11 exposes logical back buffer zero across physical flips. Rotate
    /// its live alias only after a successful presentation; dormant aliases
    /// are acquired against the new physical buffer by GetBuffer.
    pub(crate) fn dxgi_present_with_rotation(
        &mut self,
        queue: GraphicsHandle,
        buffer: GraphicsHandle,
        swapchain: u64,
        sequence: u64,
        format: u32,
        rotation: Option<(u64, GraphicsHandle)>,
    ) -> Result<(), GraphicsError> {
        let rotation = rotation.filter(|(address, _)| self.dxgi.aliases.contains_key(address));
        if let Some((address, next)) = rotation
            && (self.dxgi.aliases.get(&address) != Some(&buffer)
                || self.dxgi.owned.get(&next) != Some(&queue))
        {
            return Err(GraphicsError::ResourceLifetimeViolation);
        }
        self.dxgi_present(queue, buffer, swapchain, sequence, format)?;
        if let Some((address, next)) = rotation {
            *self
                .dxgi
                .aliases
                .get_mut(&address)
                .expect("validated surface alias") = next;
        }
        Ok(())
    }

    pub(crate) fn dxgi_present(
        &mut self,
        queue: GraphicsHandle,
        buffer: GraphicsHandle,
        swapchain: u64,
        sequence: u64,
        format: u32,
    ) -> Result<(), GraphicsError> {
        self.dxgi_validate_present(queue, buffer, format)?;
        if sequence == 0 {
            return Err(GraphicsError::InvalidDescriptor);
        }
        let resource = &self.resources[&buffer];
        let width = resource.desc.width as u32;
        let height = resource.desc.height;
        let mut frame = DxgiPresentedFrame {
            swapchain,
            sequence,
            width,
            height,
            format,
            pixels: resource.data.clone(),
            backend: self.backend_id,
        };
        self.apply_queue_waits(queue, self.backend_id)?;
        if self.backend_id == GraphicsBackendId::MetalNative {
            if let Some(error) = &self.dxgi.backend_error {
                return Err(GraphicsError::BackendError(error.clone()));
            }
            let backend = self
                .dxgi
                .backend
                .as_ref()
                .ok_or(GraphicsError::NativeMetalRequired)?;
            let pixels = backend(DxgiPresentRequest::Present(&frame))?.ok_or_else(|| {
                GraphicsError::BackendError(
                    "native presentation supplied no texture readback".into(),
                )
            })?;
            if pixels != frame.pixels {
                return Err(GraphicsError::BackendError(
                    "native presentation texture readback differs from the rendered image".into(),
                ));
            }
            frame.pixels = pixels;
        }
        let total = self
            .dxgi
            .total
            .checked_add(1)
            .ok_or(GraphicsError::InvalidDescriptor)?;
        let mut presentation = self
            .last_presentation
            .lock()
            .map_err(|_| GraphicsError::BackendError("presentation state poisoned".into()))?;
        presentation.width = width as usize;
        presentation.height = height as usize;
        presentation.pixels = frame.pixels.clone();
        presentation.frame_index = presentation.frame_index.saturating_add(1);
        presentation.draw_count = self.dxgi.draw_counts.get(&buffer).copied().unwrap_or(0);
        presentation.backend = Some(frame.backend);
        if self.dxgi.frames.len() >= MAX_DXGI_CAPTURED_FRAMES {
            self.dxgi.frames.pop_front();
        }
        self.dxgi.frames.push_back(frame);
        self.dxgi.total = total;
        Ok(())
    }
}
