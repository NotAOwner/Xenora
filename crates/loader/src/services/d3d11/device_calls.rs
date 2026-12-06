// SPDX-License-Identifier: GPL-3.0-or-later
use super::{
    D3d11, E_INVALIDARG, E_NOTIMPL, E_POINTER, Interface, Kind, S_OK, ServicesState, View, arg,
    device::{InputLayout, ShaderObject, StateDesc},
    put64,
    resources::{BufferDesc, Resource, ResourceDesc, Texture2dDesc, ViewDesc, ViewKind},
};
use crate::{imports::Win64Args, memory::GuestMemory};
use xenora_dxbc::decode::ShaderStage;

const S_FALSE: u64 = 1;

fn prepare_output(memory: &mut GuestMemory, pointer: u64) -> Result<(), u64> {
    if pointer != 0 {
        put64(memory, pointer, 0)?;
    }
    Ok(())
}

fn publish(
    d: &mut D3d11,
    memory: &mut GuestMemory,
    parent: u64,
    interface: Interface,
    kind: Kind,
    out: u64,
) -> Result<u64, u64> {
    // The optional null output requests validation only.
    if out == 0 {
        return Ok(S_FALSE);
    }
    let object = d.create(memory, interface, kind, Some(parent))?;
    if let Err(error) = put64(memory, out, object) {
        d.release(object)?;
        return Err(error);
    }
    Ok(S_OK)
}

fn put32(memory: &mut GuestMemory, address: u64, value: u32) -> Result<(), u64> {
    if address == 0 {
        return Err(E_POINTER);
    }
    memory.write_u32(address, value).map_err(|_| E_POINTER)
}

// Resource allocation/CPU access capabilities of the bounded profile.
// Shader use is further restricted by the executable DXBC subset.
fn format_support(format: u32) -> Result<u32, u64> {
    const BUFFER: u32 = 1;
    const TEXTURE2D: u32 = 0x20;
    const CPU_LOCKABLE: u32 = 0x20000;
    match format {
        28 | 41..=43 => Ok(BUFFER | TEXTURE2D | CPU_LOCKABLE),
        87 => Ok(TEXTURE2D | CPU_LOCKABLE),
        40 | 45 => Ok(TEXTURE2D),
        2..=4 | 6..=8 | 16..=18 | 30..=32 | 39 | 57 => Ok(BUFFER | CPU_LOCKABLE),
        _ => Err(E_NOTIMPL),
    }
}

fn check_feature(
    memory: &mut GuestMemory,
    feature: u32,
    address: u64,
    size: u32,
) -> Result<u64, u64> {
    // The fourteen D3D11.1 optional capabilities are not advertised.
    if feature == 5 {
        if size != 56 {
            return Err(E_INVALIDARG);
        }
        if address == 0 {
            return Err(E_POINTER);
        }
        memory
            .write_bytes(address, &[0; 56])
            .map_err(|_| E_POINTER)?;
        return Ok(S_OK);
    }
    let words = match feature {
        // DriverConcurrentCreates / DriverCommandLists.
        0 if size == 8 => [0, 0],
        // DoublePrecisionFloatShaderOps / ComputeShaders_Plus_RawAndStructuredBuffers_Via_Shader_4_x.
        // The latter is a feature-level 10.x shader profile; this implementation requires SM 5.0.
        1 | 4 if size == 4 => [0, 0],
        // D3D11_FEATURE_DATA_FORMAT_SUPPORT; the first word is the caller's input format.
        2 if size == 8 => {
            if address == 0 {
                return Err(E_POINTER);
            }
            let format = memory.read_u32(address).map_err(|_| E_POINTER)?;
            [format, format_support(format)?]
        }
        // No optional D3D11_FORMAT_SUPPORT2 bits are advertised.
        3 if size == 8 => {
            if address == 0 {
                return Err(E_POINTER);
            }
            let format = memory.read_u32(address).map_err(|_| E_POINTER)?;
            format_support(format)?;
            [format, 0]
        }
        0..=4 => return Err(E_INVALIDARG),
        _ => return Err(E_NOTIMPL),
    };
    if address == 0 {
        return Err(E_POINTER);
    }
    let mut bytes = [0; 8];
    for (index, word) in words.into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    memory
        .write_bytes(address, &bytes[..size as usize])
        .map_err(|_| E_POINTER)?;
    Ok(S_OK)
}

pub(super) fn call(
    d: &mut D3d11,
    _state: &ServicesState,
    interface: Interface,
    method: &str,
    address: u64,
    args: &Win64Args,
    memory: &mut GuestMemory,
) -> Result<u64, u64> {
    if interface == Interface::DxgiDevice {
        let Some(Kind::Device(device)) = d.live_mut(address).map(|o| &mut o.kind) else {
            return Err(E_INVALIDARG);
        };
        return match method {
            "SetGPUThreadPriority" => {
                let priority = args.rdx as i32;
                if !(-7..=7).contains(&priority) {
                    return Err(E_INVALIDARG);
                }
                // Synthetic property only; this does not change the host
                // Metal command queue's scheduling priority.
                device.gpu_thread_priority = priority;
                Ok(S_OK)
            }
            "GetGPUThreadPriority" => {
                put32(memory, args.rdx, device.gpu_thread_priority as u32)?;
                Ok(S_OK)
            }
            _ => Err(E_NOTIMPL),
        };
    }
    match method {
        "CreateBuffer" | "CreateTexture2D" => {
            let out = args.r9;
            prepare_output(memory, out)?;
            let (interface, desc) = if method == "CreateBuffer" {
                (
                    Interface::Buffer,
                    ResourceDesc::Buffer(BufferDesc::read(memory, args.rdx)?),
                )
            } else {
                (
                    Interface::Texture2d,
                    ResourceDesc::Texture2d(Texture2dDesc::read(memory, args.rdx)?),
                )
            };
            let resource = Resource::create(desc, args.r8, memory)?;
            publish(d, memory, address, interface, Kind::Resource(resource), out)
        }
        "CreateShaderResourceView"
        | "CreateUnorderedAccessView"
        | "CreateRenderTargetView"
        | "CreateDepthStencilView" => {
            let out = args.r9;
            prepare_output(memory, out)?;
            let resource_address = args.rdx;
            if d.live(resource_address)
                .is_none_or(|object| object.device != Some(address))
            {
                return Err(E_INVALIDARG);
            }
            let resource = d.resource(resource_address)?;
            let (interface, kind) = match method {
                "CreateShaderResourceView" => (Interface::ShaderResourceView, ViewKind::Srv),
                "CreateUnorderedAccessView" => (Interface::UnorderedAccessView, ViewKind::Uav),
                "CreateRenderTargetView" => (Interface::RenderTargetView, ViewKind::Rtv),
                "CreateDepthStencilView" => (Interface::DepthStencilView, ViewKind::Dsv),
                _ => unreachable!(),
            };
            let desc = ViewDesc::read(resource, kind, memory, args.r8)?;
            publish(
                d,
                memory,
                address,
                interface,
                Kind::View(View {
                    resource: resource_address,
                    desc,
                }),
                out,
            )
        }
        "CreateVertexShader" | "CreatePixelShader" | "CreateComputeShader" => {
            let out = arg(args, memory, 4)?;
            prepare_output(memory, out)?;
            let (interface, stage) = match method {
                "CreateVertexShader" => (Interface::VertexShader, ShaderStage::Vertex),
                "CreatePixelShader" => (Interface::PixelShader, ShaderStage::Pixel),
                "CreateComputeShader" => (Interface::ComputeShader, ShaderStage::Compute),
                _ => unreachable!(),
            };
            let shader = ShaderObject::read(args.rdx, args.r8, args.r9, stage, memory)?;
            publish(d, memory, address, interface, Kind::Shader(shader), out)
        }
        "CreateInputLayout" => {
            let length = arg(args, memory, 4)?;
            let out = arg(args, memory, 5)?;
            prepare_output(memory, out)?;
            let layout = InputLayout::read(memory, args.rdx, args.r8 as u32, args.r9, length)?;
            publish(
                d,
                memory,
                address,
                Interface::InputLayout,
                Kind::InputLayout(layout),
                out,
            )
        }
        "CreateSamplerState"
        | "CreateRasterizerState"
        | "CreateDepthStencilState"
        | "CreateBlendState" => {
            let out = args.r8;
            prepare_output(memory, out)?;
            let interface = match method {
                "CreateSamplerState" => Interface::Sampler,
                "CreateRasterizerState" => Interface::Rasterizer,
                "CreateDepthStencilState" => Interface::DepthStencil,
                "CreateBlendState" => Interface::Blend,
                _ => unreachable!(),
            };
            let state = StateDesc::read(memory, interface, args.rdx)?;
            publish(d, memory, address, interface, Kind::State(state), out)
        }
        "GetImmediateContext" => {
            put64(memory, args.rdx, 0)?;
            let context = d.immediate(memory, address)?;
            if let Err(error) = put64(memory, args.rdx, context) {
                d.release(context)?;
                return Err(error);
            }
            Ok(S_OK)
        }
        "GetFeatureLevel" | "GetCreationFlags" => {
            let Some(Kind::Device(device)) = d.live(address).map(|o| &o.kind) else {
                return Err(E_INVALIDARG);
            };
            Ok(if method == "GetFeatureLevel" {
                device.feature_level
            } else {
                device.flags
            }
            .into())
        }
        "GetDeviceRemovedReason" | "GetExceptionMode" => Ok(S_OK),
        "SetExceptionMode" if args.rdx as u32 == 0 => Ok(S_OK),
        "CheckFeatureSupport" => check_feature(memory, args.rdx as u32, args.r8, args.r9 as u32),
        "CheckFormatSupport" => {
            put32(memory, args.r8, 0)?;
            let support = format_support(args.rdx as u32)?;
            put32(memory, args.r8, support)?;
            Ok(S_OK)
        }
        "CheckMultisampleQualityLevels" => {
            put32(memory, args.r9, 0)?;
            let samples = args.r8 as u32;
            if !(1..=32).contains(&samples) {
                return Err(E_INVALIDARG);
            }
            let support = format_support(args.rdx as u32)?;
            put32(
                memory,
                args.r9,
                u32::from(samples == 1 && support & 0x20 != 0),
            )?;
            Ok(S_OK)
        }
        _ => Err(E_NOTIMPL),
    }
}

pub(super) fn write_view_desc(
    interface: Interface,
    desc: ViewDesc,
    memory: &mut GuestMemory,
    pointer: u64,
) -> Result<(), u64> {
    // Sizes include the largest union member of the public ABI. Unused
    // fields are zeroed; Texture2D SRV has one mip, DSV has a flags word.
    let mut words = [0u32; 6];
    words[0] = desc.format;
    words[1] = desc.dimension;
    let is_buffer = matches!(desc.dimension, 1 | 11) && interface != Interface::DepthStencilView;
    let size = match interface {
        Interface::ShaderResourceView => {
            if is_buffer {
                words[2] = desc.first_element;
                words[3] = desc.num_elements;
                words[4] = desc.flags;
            } else {
                words[3] = 1;
            }
            24
        }
        Interface::UnorderedAccessView => {
            if is_buffer {
                words[2] = desc.first_element;
                words[3] = desc.num_elements;
                words[4] = desc.flags;
            }
            20
        }
        Interface::RenderTargetView => {
            if is_buffer {
                words[2] = desc.first_element;
                words[3] = desc.num_elements;
            }
            20
        }
        Interface::DepthStencilView => {
            words[2] = desc.flags;
            24
        }
        _ => return Err(E_INVALIDARG),
    };
    if pointer == 0 {
        return Err(E_POINTER);
    }
    let mut bytes = [0u8; 24];
    for (index, word) in words.into_iter().enumerate() {
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    memory
        .write_bytes(pointer, &bytes[..size])
        .map_err(|_| E_POINTER)
}
