// SPDX-License-Identifier: GPL-3.0-or-later

//! End-to-end translated RDNA2 graphics through the guest-facing graphics
//! context: a root b0 constant buffer, an indexed multi-triangle draw, a
//! sampled texture and a D32 depth attachment.

use xenora_loader::graphics::{
    CommandListType, DescriptorRange, DescriptorRangeType, GraphicsContext, ResourceDesc,
    ResourceDimension, ResourceStates, RootParameter, RootSignatureDesc, SamplerDesc,
    ShaderResourceViewDesc, ShaderVisibility, SrvDimension,
};
use xenora_loader::memory::{GuestMemory, MemoryPermissions};

const WIDTH: usize = 512;
const HEIGHT: usize = 512;
const VERTEX_ADDRESS: u64 = 0x10_0000;
const INDEX_ADDRESS: u64 = 0x11_0000;
const TEXTURE_ADDRESS: u64 = 0x12_0000;
const CBV_ADDRESS: u64 = 0x13_0000;

fn table(range_type: DescriptorRangeType) -> RootParameter {
    RootParameter::DescriptorTable {
        ranges: vec![DescriptorRange {
            range_type,
            num_descriptors: 1,
            base_shader_register: 0,
            register_space: 0,
            offset_in_descriptors_from_table_start: 0,
        }],
        visibility: ShaderVisibility::Pixel,
    }
}

fn buffer_desc(bytes: usize) -> ResourceDesc {
    ResourceDesc {
        dimension: ResourceDimension::Buffer,
        width: bytes as u64,
        height: 1,
        depth_or_array_size: 1,
        mip_levels: 1,
        format_rgba8: false,
    }
}

#[test]
fn translated_guest_indexed_mvp_texture_depth_scene_matches_analytic_pixels_at_512() {
    let positions: [[f32; 4]; 7] = [
        [-2.0, -2.0, 0.5, 1.0],
        [6.0, -2.0, 0.5, 1.0],
        [-2.0, 6.0, 0.5, 1.0],
        [-1.0, -1.0, 0.25, 1.0],
        [0.992_187_5, -1.0, 0.25, 1.0],
        [-1.0, 1.0, 0.25, 1.0],
        [0.992_187_5, 1.0, 0.25, 1.0],
    ];
    let attributes: [[f32; 4]; 7] = [
        [0.0, 1.0, 0.0, 1.0],
        [2.0, 1.0, 0.0, 1.0],
        [0.0, -1.0, 0.0, 1.0],
        [0.75, 0.75, 0.0, 1.0],
        [0.75, 0.75, 0.0, 1.0],
        [0.75, 0.75, 0.0, 1.0],
        [0.75, 0.75, 0.0, 1.0],
    ];
    let mut vertices = Vec::new();
    for (position, attribute) in positions.iter().zip(attributes) {
        for value in position.iter().chain(attribute.iter()) {
            vertices.extend_from_slice(&(*value).to_le_bytes());
        }
    }
    let indices = [0_u16, 1, 2, 3, 4, 5, 5, 4, 6];
    let index_bytes = indices
        .iter()
        .flat_map(|index| index.to_le_bytes())
        .collect::<Vec<_>>();
    let texels: [u8; 16] = [
        255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
    ];
    let mut matrix = [0_u8; 256];
    for (index, value) in [
        0.5_f32, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
    .iter()
    .enumerate()
    {
        matrix[index * 4..index * 4 + 4].copy_from_slice(&(*value).to_le_bytes());
    }

    let mut memory = GuestMemory::new();
    memory
        .map_region(VERTEX_ADDRESS, 0x40_000, MemoryPermissions::READ_WRITE)
        .expect("input memory");
    memory
        .write_bytes(VERTEX_ADDRESS, &vertices)
        .expect("vertex bytes");
    memory
        .write_bytes(INDEX_ADDRESS, &index_bytes)
        .expect("index bytes");
    memory
        .write_bytes(TEXTURE_ADDRESS, &texels)
        .expect("texture bytes");
    memory
        .write_bytes(CBV_ADDRESS, &matrix)
        .expect("matrix bytes");

    let mut graphics = GraphicsContext::new();
    let device = graphics.create_device().expect("device");
    let queue = graphics
        .create_command_queue(device, CommandListType::Direct)
        .expect("queue");
    let allocator = graphics
        .create_command_allocator(device, CommandListType::Direct)
        .expect("allocator");
    let list = graphics
        .create_command_list(device, allocator, CommandListType::Direct)
        .expect("command list");

    let vertex_buffer = graphics
        .create_committed_resource(
            device,
            buffer_desc(vertices.len()),
            ResourceStates::VERTEX_AND_CONSTANT_BUFFER,
            Some(VERTEX_ADDRESS),
        )
        .expect("vertex buffer");
    let index_buffer = graphics
        .create_committed_resource(
            device,
            buffer_desc(index_bytes.len()),
            ResourceStates::INDEX_BUFFER,
            Some(INDEX_ADDRESS),
        )
        .expect("index buffer");
    let texture = graphics
        .create_committed_texture2d(
            device,
            2,
            2,
            28,
            ResourceStates::PIXEL_SHADER_RESOURCE,
            Some(TEXTURE_ADDRESS),
        )
        .expect("texture");
    let target = graphics
        .create_committed_resource(
            device,
            ResourceDesc {
                dimension: ResourceDimension::Texture2D,
                width: WIDTH as u64,
                height: HEIGHT as u32,
                depth_or_array_size: 1,
                mip_levels: 1,
                format_rgba8: true,
            },
            ResourceStates::RENDER_TARGET,
            None,
        )
        .expect("render target");
    let depth_target = graphics
        .create_depth_stencil(device, WIDTH as u32, HEIGHT as u32)
        .expect("depth target");

    let srv_heap = graphics
        .create_descriptor_heap(device, 0, 1, true)
        .expect("SRV heap");
    let sampler_heap = graphics
        .create_descriptor_heap(device, 1, 1, true)
        .expect("sampler heap");
    graphics
        .create_shader_resource_view(
            texture,
            &ShaderResourceViewDesc {
                format: 28,
                view_dimension: SrvDimension::Texture2D,
                most_detailed_mip: 0,
                mip_levels: 1,
            },
            graphics
                .cpu_descriptor_handle_for_heap_start(srv_heap)
                .expect("SRV CPU handle"),
        )
        .expect("SRV");
    graphics
        .create_sampler(
            &SamplerDesc::point_clamp(),
            graphics
                .cpu_descriptor_handle_for_heap_start(sampler_heap)
                .expect("sampler CPU handle"),
        )
        .expect("sampler");

    let root_signature = graphics
        .create_root_signature(
            device,
            &RootSignatureDesc {
                parameters: vec![
                    table(DescriptorRangeType::Srv),
                    table(DescriptorRangeType::Sampler),
                    RootParameter::Cbv {
                        visibility: ShaderVisibility::All,
                    },
                ],
                static_sampler_count: 0,
            },
        )
        .expect("root signature");
    let pipeline = graphics
        .create_graphics_pipeline_state(
            device,
            root_signature,
            include_bytes!("../../../fixtures/rdna2/x9-mvp-vs.bin"),
            include_bytes!("../../../fixtures/rdna2/x9-sample-ps.bin"),
        )
        .expect("translated pipeline");

    graphics
        .cmd_set_descriptor_heaps(list, &[srv_heap, sampler_heap])
        .expect("bind heaps");
    graphics
        .cmd_set_graphics_root_signature(list, root_signature)
        .expect("bind root signature");
    graphics
        .cmd_set_graphics_root_descriptor_table(
            list,
            0,
            graphics
                .gpu_descriptor_handle_for_heap_start(srv_heap)
                .expect("SRV GPU handle"),
        )
        .expect("bind SRV table");
    graphics
        .cmd_set_graphics_root_descriptor_table(
            list,
            1,
            graphics
                .gpu_descriptor_handle_for_heap_start(sampler_heap)
                .expect("sampler GPU handle"),
        )
        .expect("bind sampler table");
    graphics
        .cmd_set_graphics_root_constant_buffer_view(list, 2, CBV_ADDRESS)
        .expect("bind root CBV");
    graphics
        .cmd_set_pipeline_state(list, pipeline)
        .expect("bind pipeline");
    graphics
        .cmd_set_render_targets(list, Some(target), [0, 0, 0, 255])
        .expect("bind target");
    graphics
        .cmd_set_depth_stencil_target(list, Some(depth_target))
        .expect("bind depth");
    graphics
        .cmd_clear_depth_stencil(list, depth_target, 1.0)
        .expect("clear depth");
    graphics
        .cmd_set_depth_stencil_state(list, true, true)
        .expect("depth state");
    graphics
        .cmd_set_viewport(list, WIDTH, HEIGHT)
        .expect("viewport");
    graphics
        .cmd_set_vertex_buffer(list, vertex_buffer, 0, 32)
        .expect("vertex buffer binding");
    graphics
        .cmd_set_index_buffer(list, index_buffer, 0, 57)
        .expect("index buffer binding");
    graphics
        .cmd_draw_indexed_instanced(list, 9, 1, 0, 0, 0)
        .expect("draw");
    graphics.close_command_list(list).expect("close");
    let output = graphics
        .execute_command_list(queue, list, &memory)
        .expect("execute translated guest scene");

    assert_eq!(output.width, WIDTH);
    assert_eq!(output.height, HEIGHT);
    assert_eq!(output.draw_count, 1);
    let mut expected = Vec::new();
    let mut expected_depth = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let foreground = (128..383).contains(&x) && (128..384).contains(&y);
            let color = if foreground {
                [255, 255, 255, 255]
            } else if y < 256 {
                if x < 256 {
                    [255, 0, 0, 255]
                } else {
                    [0, 255, 0, 255]
                }
            } else if x < 256 {
                [0, 0, 255, 255]
            } else {
                [255, 255, 255, 255]
            };
            expected.extend_from_slice(&color);
            expected_depth
                .extend_from_slice(&(if foreground { 0.25_f32 } else { 0.5 }).to_le_bytes());
        }
    }
    assert_eq!(output.pixels, expected);
    assert_eq!(
        graphics.resource_bytes(depth_target).expect("depth bytes"),
        expected_depth.as_slice()
    );
}
