// SPDX-License-Identifier: GPL-3.0-or-later
//! Known-answer coarse/fine derivatives from an independent triangle equation.
//! Microsoft Learn describes SM5 coarse derivative pair selection as
//! vendor-defined. The reference profile selects the top row/left column.
use xenora_dxbc::{
    decode::Shader,
    interp::{
        AddressMode, AlphaBlend, BlendState, CullMode, Filter, RasterInputs, RasterState,
        SamplerState, render_bound,
    },
    msl::graphics_msl_bound,
};

const TRIANGLE: [[f32; 4]; 3] = [[-1., 1., 0.25, 1.], [2., 2., 0.5, 2.], [-4., -4., 1., 4.]];
const VALUES: [[f32; 4]; 3] = [[0.; 4], [0.5, 0., 0., 0.], [0.25, 0., 0., 0.]];
const CLEAR: [u8; 64] = [127; 64];

fn emit(words: &mut Vec<u32>, op: u32, operands: &[u32]) {
    words.push(op | ((operands.len() as u32 + 1) << 24));
    words.extend(operands);
}

fn decode(mut words: Vec<u32>) -> Shader {
    words[1] = words.len() as u32;
    Shader::decode(
        &words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

fn shaders(register: u32, mode: u32, divergent: bool) -> (Shader, Shader) {
    let mut vertex = vec![0x0001_0050, 0];
    emit(&mut vertex, 95, &[0x0010_10f2, 0]);
    emit(&mut vertex, 95, &[0x0010_10f2, 1]);
    emit(&mut vertex, 103, &[0x0010_20f2, 0, 1]);
    emit(&mut vertex, 101, &[0x0010_20f2, register + 1]);
    emit(&mut vertex, 54, &[0x0010_20f2, 0, 0x0010_1e46, 0]);
    emit(
        &mut vertex,
        54,
        &[0x0010_20f2, register + 1, 0x0010_1e46, 1],
    );
    emit(&mut vertex, 62, &[]);
    let mut pixel = vec![0x0000_0050, 0];
    emit(&mut pixel, 98 | (mode << 11), &[0x0010_10f2, register]);
    emit(&mut pixel, 101, &[0x0010_20f2, 0]);
    if divergent {
        emit(&mut pixel, 31 | 0x0004_0000, &[0x0010_1006, register]);
    }
    for (opcode, mask) in [(122, 1), (124, 2), (123, 4), (125, 8)] {
        emit(
            &mut pixel,
            opcode,
            &[0x0010_2002 | (mask << 4), 0, 0x0010_1006, register],
        );
    }
    if divergent {
        emit(&mut pixel, 21, &[]);
    }
    emit(&mut pixel, 62, &[]);
    (decode(vertex), decode(pixel))
}

fn expected(mode: u32) -> Vec<u8> {
    // Screen triangle corners (0,0), (4,0), (0,4). Values 0, 1/2, 1/4;
    // reciprocal clip w 1, 1/2, 1/4. Derive scalar interpolation independently.
    let sample = |x: usize, y: usize| -> f32 {
        let x = f64::from(x as u32) + 0.5;
        let y = f64::from(y as u32) + 0.5;
        match mode {
            1 => 0.,
            2 => ((x / 16. + y / 64.) / (1. - x / 8. - 3. * y / 16.)) as f32,
            4 => (x / 8. + y / 16.) as f32,
            _ => unreachable!(),
        }
    };
    let mut pixels = CLEAR.to_vec();
    for y in 0..4 {
        for x in 0..4 {
            // The descending diagonal is exclusive by the top-left rule.
            if x + y > 2 {
                continue;
            }
            let x0 = x & !1;
            let y0 = y & !1;
            let values = [
                sample(x0 + 1, y0) - sample(x0, y0),
                sample(x0, y0 + 1) - sample(x0, y0),
                sample(x0 + 1, y) - sample(x0, y),
                sample(x, y0 + 1) - sample(x, y0),
            ];
            pixels[(y * 4 + x) * 4..(y * 4 + x) * 4 + 4].copy_from_slice(
                &values.map(|value| (value.clamp(0., 1.) * 255. + 0.5).floor() as u8),
            );
        }
    }
    pixels
}

fn state() -> RasterState {
    RasterState {
        viewport: [0., 0., 4., 4., 0., 1.],
        scissor: None,
        cull: CullMode::None,
        front_counter_clockwise: false,
        depth_compare: None,
        depth_write: false,
        blend: BlendState {
            enabled: false,
            write_mask: 15,
            alpha: AlphaBlend::OneZero,
        },
        sampler: SamplerState {
            filter: Filter::Point,
            address_u: AddressMode::Clamp,
            address_v: AddressMode::Clamp,
        },
    }
}

fn inputs() -> RasterInputs<'static> {
    RasterInputs {
        vertices: &TRIANGLE,
        auxiliary: &VALUES,
        vertex_cbv: &[],
        extent: [4, 4],
        color: &CLEAR,
        depth: None,
        texture: None,
    }
}

#[test]
fn input_quad_derivatives_across_registers() {
    for register in 0..8 {
        for mode in [1, 2, 4] {
            let (vertex, pixel) = shaders(register, mode, false);
            let image = render_bound(&vertex, &pixel, &inputs(), &state()).unwrap();
            assert_eq!(
                image.color,
                expected(mode),
                "register {register}, mode {mode}"
            );
            assert!(graphics_msl_bound(&vertex, &pixel).is_ok());
        }
    }
    let perspective = expected(2);
    assert_ne!(perspective[16], perspective[18]);
    assert_ne!(perspective[5], perspective[7]);
    let (vertex, divergent) = shaders(7, 2, true);
    assert!(
        graphics_msl_bound(&vertex, &divergent)
            .unwrap_err()
            .message
            .contains("top-level")
    );
}

#[cfg(feature = "gpu-tests")]
#[test]
fn native_input_quad_derivatives_across_registers() {
    use xenora_metal::{ColorWriteMask, DxbcCullMode, NativeCompute, dxbc as metal};
    let gpu = NativeCompute::new().expect("native Metal device");
    let colors = [metal::ColorInput {
        rgba8: &CLEAR,
        blend: None,
        write_mask: ColorWriteMask::ALL,
    }];
    for register in [0, 3, 7] {
        for mode in [1, 2, 4] {
            let (vertex, pixel) = shaders(register, mode, false);
            let source = graphics_msl_bound(&vertex, &pixel).unwrap();
            let result = metal::render_pass_bound(
                &gpu,
                &source,
                metal::RasterPassInputs {
                    instance_count: 1,
                    vertices: &TRIANGLE,
                    auxiliary: &VALUES,
                    vertex_cbv: &[],
                    extent: [4, 4],
                    colors: &colors,
                    depth: None,
                    texture: None,
                },
                metal::RasterPassState {
                    viewport: [0., 0., 4., 4., 0., 1.],
                    scissor: None,
                    cull: DxbcCullMode::None,
                    front_counter_clockwise: false,
                    depth_compare: None,
                    depth_write: false,
                    stencil: None,
                    sampler: xenora_texture::SamplerDesc::nearest_clamp(),
                    writes_depth: false,
                    depth_bias: None,
                    count_visibility: false,
                },
            )
            .unwrap();
            assert_eq!(
                result.colors[0],
                expected(mode),
                "register {register}, mode {mode}"
            );
        }
    }
}
