// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent CPU execution of the bounded translated RDNA2 graphics subset.
//!
//! This module is intentionally not a complete GPU. It executes the verified
//! scalar/vector operations needed by Xenora's translated vertex/pixel ABI,
//! rasterizes one indexed triangle-list draw into a persistent color/depth
//! pair, and rejects every other instruction or input. Pixel centers exactly
//! on triangle edges are rejected rather than resolved by a fill rule.

use std::fmt;

use crate::depth::CompareFunction;
use crate::indexed::RefIndices;
use crate::texture_sampling::{Rgba8TextureDesc, sample_rgba8_2d};
use crate::{
    CompareSource, DecodedInstruction, GraphicsExportTarget, GraphicsInterpolationPhase, Op,
    Source, decode,
};

/// Largest width of one reference translated target.
pub const MAX_TRANSLATED_WIDTH: usize = 1920;
/// Largest height of one reference translated target.
pub const MAX_TRANSLATED_HEIGHT: usize = 1080;
/// Largest bytes in one logical constant buffer.
pub const MAX_CONSTANT_BUFFER_BYTES: usize = 4096;
const MAX_VERTICES: usize = 1024;
const MAX_INDICES: usize = 4096;

/// One logical constant buffer binding.
#[derive(Clone, Copy, Debug)]
pub struct RefConstantBuffer<'a> {
    pub slot: u8,
    pub bytes: &'a [u8],
}

/// Depth state of the single indexed draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefTranslatedDepth {
    pub clear: f32,
    pub compare: CompareFunction,
    pub write: bool,
}

/// A complete translated indexed scene in the synthetic graphics ABI.
#[derive(Clone, Copy, Debug)]
pub struct RefTranslatedScene<'a> {
    pub vertex_shader: &'a [u8],
    pub pixel_shader: &'a [u8],
    pub extent: [usize; 2],
    pub clear_color: [u8; 4],
    pub positions: &'a [[f32; 4]],
    pub attributes: &'a [[f32; 4]],
    pub indices: RefIndices<'a>,
    pub start_index: usize,
    pub index_count: usize,
    pub base_vertex: i32,
    pub texture: Option<(&'a [u8], usize, usize)>,
    pub constant_buffers: &'a [RefConstantBuffer<'a>],
    pub depth: Option<RefTranslatedDepth>,
}

/// Exact row-major color and stored depth output.
#[derive(Clone, Debug, PartialEq)]
pub struct RefTranslatedOutput {
    pub color: Vec<[u8; 4]>,
    pub depth: Option<Vec<f32>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GraphicsRefError {
    Extent,
    Geometry,
    ConstantBuffer,
    Texture,
    Decode(String),
    Unsupported(&'static str),
    MissingExport(&'static str),
    EdgeTie(usize, usize),
    Depth,
}

impl fmt::Display for GraphicsRefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for GraphicsRefError {}

fn unsupported<T>(reason: &'static str) -> Result<T, GraphicsRefError> {
    Err(GraphicsRefError::Unsupported(reason))
}

fn decode_stage(
    code: &[u8],
    stage: &'static str,
) -> Result<Vec<DecodedInstruction>, GraphicsRefError> {
    let program = decode(code).map_err(|error| GraphicsRefError::Decode(error.to_string()))?;
    if !matches!(
        program.last().map(|instruction| instruction.op),
        Some(Op::End)
    ) || program[..program.len().saturating_sub(1)]
        .iter()
        .any(|instruction| instruction.op == Op::End)
    {
        return Err(GraphicsRefError::Decode(format!(
            "{stage} shader must end with exactly one s_endpgm"
        )));
    }
    Ok(program)
}

#[derive(Clone, Copy, Debug, Default)]
struct VertexOutput {
    position: [f32; 4],
    parameters: [[f32; 4]; 8],
    has_position: bool,
    parameters_mask: u16,
}

struct StageRegisters<'a> {
    vector: [Option<u32>; 256],
    scalar: [Option<u32>; 128],
    pending_scalar: Vec<(u8, u32)>,
    constants: &'a [RefConstantBuffer<'a>],
}

impl<'a> StageRegisters<'a> {
    fn new(constants: &'a [RefConstantBuffer<'a>]) -> Self {
        Self {
            vector: [None; 256],
            scalar: [None; 128],
            pending_scalar: Vec::new(),
            constants,
        }
    }

    fn vector(&self, register: u8) -> Result<u32, GraphicsRefError> {
        self.vector[usize::from(register)].ok_or(GraphicsRefError::Unsupported(
            "read of an uninitialized VGPR",
        ))
    }

    fn scalar(&self, register: u8) -> Result<u32, GraphicsRefError> {
        if self
            .pending_scalar
            .iter()
            .any(|(pending, _)| *pending == register)
        {
            return Err(GraphicsRefError::Unsupported(
                "SGPR read before scalar load wait",
            ));
        }
        self.scalar[usize::from(register)].ok_or(GraphicsRefError::Unsupported(
            "read of an uninitialized SGPR",
        ))
    }

    fn source(&self, source: CompareSource) -> Result<u32, GraphicsRefError> {
        match source {
            CompareSource::Vector(register) => self.vector(register),
            CompareSource::Scalar(register) => self.scalar(register),
            CompareSource::Immediate(bits) => Ok(bits),
        }
    }

    fn scalar_source(&self, source: Source) -> Result<u32, GraphicsRefError> {
        match source {
            Source::Register(register) => self.scalar(register),
            Source::Immediate(bits) => Ok(bits),
        }
    }

    fn constant_words(
        &self,
        resource: u8,
        byte_offset: u32,
        dwords: u8,
    ) -> Result<Vec<u32>, GraphicsRefError> {
        if !(28..=40).contains(&resource) || !resource.is_multiple_of(4) {
            return Err(GraphicsRefError::ConstantBuffer);
        }
        let slot = (resource - 28) / 4;
        let binding = self
            .constants
            .iter()
            .find(|binding| binding.slot == slot)
            .ok_or(GraphicsRefError::ConstantBuffer)?;
        let start = usize::try_from(byte_offset).map_err(|_| GraphicsRefError::ConstantBuffer)?;
        let byte_len = usize::from(dwords) * 4;
        let end = start
            .checked_add(byte_len)
            .ok_or(GraphicsRefError::ConstantBuffer)?;
        if start % 4 != 0 || end > binding.bytes.len() || end > MAX_CONSTANT_BUFFER_BYTES {
            return Err(GraphicsRefError::ConstantBuffer);
        }
        Ok(binding.bytes[start..end]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect())
    }
}

fn execute_vertex(
    program: &[DecodedInstruction],
    position: [f32; 4],
    attributes: [f32; 4],
    constants: &[RefConstantBuffer<'_>],
) -> Result<VertexOutput, GraphicsRefError> {
    let mut registers = StageRegisters::new(constants);
    for (index, value) in position.iter().chain(&attributes).enumerate() {
        registers.vector[index] = Some(value.to_bits());
    }
    let mut output = VertexOutput::default();
    for instruction in program {
        match instruction.op {
            Op::End => break,
            Op::ScalarLoad {
                data,
                resource,
                offset,
                register,
                dwords,
            } => {
                let dynamic = register
                    .map(|register| registers.scalar(register))
                    .transpose()?;
                let byte_offset = offset
                    .checked_add(dynamic.unwrap_or(0))
                    .ok_or(GraphicsRefError::ConstantBuffer)?;
                for (index, word) in registers
                    .constant_words(resource, byte_offset, dwords)?
                    .into_iter()
                    .enumerate()
                {
                    registers.pending_scalar.push((data + index as u8, word));
                }
            }
            Op::WaitScalar => {
                for (register, value) in registers.pending_scalar.drain(..) {
                    registers.scalar[usize::from(register)] = Some(value);
                }
            }
            Op::Move(dst, source) => {
                registers.vector[usize::from(dst)] = Some(registers.scalar_source(source)?);
            }
            Op::MoveScalar(dst, source) => {
                registers.vector[usize::from(dst)] = Some(registers.scalar(source)?);
            }
            Op::VectorFloat(kind, dst, src0, src1) => {
                let value = kind
                    .apply(registers.source(src0)?, registers.vector(src1)?)
                    .ok_or(GraphicsRefError::Unsupported(
                        "binary32 operand or result outside the reference domain",
                    ))?;
                registers.vector[usize::from(dst)] = Some(value);
            }
            Op::GraphicsExport { target, sources } => {
                let mut values = [0.0; 4];
                for (slot, source) in sources.iter().enumerate() {
                    values[slot] = f32::from_bits(registers.vector(*source)?);
                }
                match target {
                    GraphicsExportTarget::Position0 => {
                        output.position = values;
                        output.has_position = true;
                    }
                    GraphicsExportTarget::Parameter(index) if index < 8 => {
                        output.parameters[usize::from(index)] = values;
                        output.parameters_mask |= 1 << index;
                    }
                    _ => return unsupported("vertex export other than POS0 and PARAM0-7"),
                }
            }
            _ => {
                return unsupported(
                    "vertex shader operation outside the bounded reference graphics subset",
                );
            }
        }
    }
    if !output.has_position {
        return Err(GraphicsRefError::MissingExport("POS0"));
    }
    Ok(output)
}

struct PixelContext<'a> {
    attributes: &'a [[f32; 4]; 8],
    texture: Option<(&'a [u8], usize, usize)>,
}

fn execute_pixel(
    program: &[DecodedInstruction],
    context: &PixelContext<'_>,
    constants: &[RefConstantBuffer<'_>],
) -> Result<([f32; 4], Option<f32>), GraphicsRefError> {
    let mut registers = StageRegisters::new(constants);
    let mut color = None::<[f32; 4]>;
    let mut depth = None::<f32>;
    let mut pc = 0;
    while pc < program.len() {
        let instruction = program[pc];
        pc += 1;
        match instruction.op {
            Op::End => break,
            Op::ScalarLoad {
                data,
                resource,
                offset,
                register,
                dwords,
            } => {
                let dynamic = register
                    .map(|register| registers.scalar(register))
                    .transpose()?;
                let byte_offset = offset
                    .checked_add(dynamic.unwrap_or(0))
                    .ok_or(GraphicsRefError::ConstantBuffer)?;
                for (index, word) in registers
                    .constant_words(resource, byte_offset, dwords)?
                    .into_iter()
                    .enumerate()
                {
                    registers.pending_scalar.push((data + index as u8, word));
                }
            }
            Op::WaitScalar => {
                for (register, value) in registers.pending_scalar.drain(..) {
                    registers.scalar[usize::from(register)] = Some(value);
                }
            }
            Op::Move(dst, source) => {
                registers.vector[usize::from(dst)] = Some(registers.scalar_source(source)?);
            }
            Op::MoveScalar(dst, source) => {
                registers.vector[usize::from(dst)] = Some(registers.scalar(source)?);
            }
            Op::VectorFloat(kind, dst, src0, src1) => {
                if dst < 2 {
                    return unsupported("pixel VGPRs 0 and 1 are reserved for interpolation");
                }
                let value = kind
                    .apply(registers.source(src0)?, registers.vector(src1)?)
                    .ok_or(GraphicsRefError::Unsupported(
                        "binary32 operand or result outside the reference domain",
                    ))?;
                registers.vector[usize::from(dst)] = Some(value);
            }
            Op::GraphicsInterpolate {
                phase: GraphicsInterpolationPhase::First,
                dst,
                coordinate,
                attribute,
                component,
            } => {
                if coordinate != 0 || attribute > 7 {
                    return unsupported(
                        "interpolation coordinate or attribute outside the bounded ABI",
                    );
                }
                let Some(second) = program.get(pc).copied() else {
                    return Err(GraphicsRefError::MissingExport(
                        "paired interpolation phase",
                    ));
                };
                if second.op
                    != (Op::GraphicsInterpolate {
                        phase: GraphicsInterpolationPhase::Second,
                        dst,
                        coordinate: 1,
                        attribute,
                        component,
                    })
                {
                    return unsupported("unpaired or mismatched interpolation phases");
                }
                pc += 1;
                registers.vector[usize::from(dst)] = Some(
                    context.attributes[usize::from(attribute)][usize::from(component)].to_bits(),
                );
            }
            Op::GraphicsInterpolate {
                phase: GraphicsInterpolationPhase::Second,
                ..
            } => return unsupported("second interpolation phase without its first phase"),
            Op::ImageSample {
                dst,
                coord,
                resource,
                sampler,
                dmask,
                explicit_lod,
                biased,
            } => {
                if resource != 0 || sampler != 8 || explicit_lod || biased || dmask != 0xf {
                    return unsupported(
                        "image sample outside texture/sampler zero full-mask LZ subset",
                    );
                }
                let Some((bytes, width, height)) = context.texture else {
                    return Err(GraphicsRefError::Texture);
                };
                let desc = Rgba8TextureDesc::new_packed(width, height, 1)
                    .map_err(|_| GraphicsRefError::Texture)?;
                let texel = sample_rgba8_2d(
                    bytes,
                    &desc,
                    0,
                    f32::from_bits(registers.vector(coord)?),
                    f32::from_bits(registers.vector(coord + 1)?),
                )
                .map_err(|_| GraphicsRefError::Texture)?;
                for component in 0..4 {
                    registers.vector[usize::from(dst) + component] =
                        Some((f32::from(texel[component]) / 255.0).to_bits());
                }
            }
            Op::GraphicsExport { target, sources } => {
                let read = || -> Result<[f32; 4], GraphicsRefError> {
                    let mut values = [0.0; 4];
                    for (slot, source) in sources.iter().enumerate() {
                        values[slot] = f32::from_bits(registers.vector(*source)?);
                    }
                    Ok(values)
                };
                match target {
                    GraphicsExportTarget::RenderTarget { index: 0, .. } => color = Some(read()?),
                    GraphicsExportTarget::Depth { .. } => depth = Some(read()?[0]),
                    _ => return unsupported("pixel export other than MRT0 and MRTZ depth"),
                }
            }
            _ => {
                return unsupported(
                    "pixel shader operation outside the bounded reference graphics subset",
                );
            }
        }
    }
    Ok((color.ok_or(GraphicsRefError::MissingExport("MRT0"))?, depth))
}

fn edge(a: [f64; 3], b: [f64; 3], p: [f64; 3]) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn byte_color(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8
}

/// Execute one translated indexed scene on the deterministic CPU reference.
///
/// The reference requires clip-space `w == 1` and completely unclipped
/// triangles. Inputs that cross clip planes or exactly hit pixel centers are
/// rejected rather than approximated.
pub fn render_translated(
    scene: &RefTranslatedScene<'_>,
) -> Result<RefTranslatedOutput, GraphicsRefError> {
    let [width, height] = scene.extent;
    if width == 0 || height == 0 || width > MAX_TRANSLATED_WIDTH || height > MAX_TRANSLATED_HEIGHT {
        return Err(GraphicsRefError::Extent);
    }
    if scene.positions.len() != scene.attributes.len()
        || scene.positions.is_empty()
        || scene.positions.len() > MAX_VERTICES
        || scene.indices.len() > MAX_INDICES
        || scene.index_count == 0
        || !scene.index_count.is_multiple_of(3)
    {
        return Err(GraphicsRefError::Geometry);
    }
    let mut seen = [false; 4];
    for binding in scene.constant_buffers {
        if binding.slot > 3
            || seen[usize::from(binding.slot)]
            || binding.bytes.len() % 256 != 0
            || binding.bytes.is_empty()
            || binding.bytes.len() > MAX_CONSTANT_BUFFER_BYTES
        {
            return Err(GraphicsRefError::ConstantBuffer);
        }
        seen[usize::from(binding.slot)] = true;
    }
    if let Some((bytes, tex_width, tex_height)) = scene.texture
        && (tex_width == 0 || tex_height == 0 || bytes.len() < tex_width * tex_height * 4)
    {
        return Err(GraphicsRefError::Texture);
    }
    if let Some(depth) = scene.depth
        && (!(0.0..=1.0).contains(&depth.clear)
            || (!depth.write && depth.compare == CompareFunction::Never))
    {
        return Err(GraphicsRefError::Depth);
    }

    let vertex_program = decode_stage(scene.vertex_shader, "vertex")?;
    let pixel_program = decode_stage(scene.pixel_shader, "pixel")?;
    let vertex_count = scene.positions.len();
    let end = scene
        .start_index
        .checked_add(scene.index_count)
        .filter(|&end| end <= scene.indices.len())
        .ok_or(GraphicsRefError::Geometry)?;
    let mut vertices = Vec::with_capacity(vertex_count);
    for index in 0..vertex_count {
        let output = execute_vertex(
            &vertex_program,
            scene.positions[index],
            scene.attributes[index],
            scene.constant_buffers,
        )?;
        if output.position[3] != 1.0
            || output.position.iter().any(|value| !value.is_finite())
            || !(0.0..=1.0).contains(&output.position[2])
        {
            return Err(GraphicsRefError::Geometry);
        }
        vertices.push(output);
    }

    let mut color = vec![scene.clear_color; width * height];
    let mut stored_depth = scene.depth.map(|depth| vec![depth.clear; width * height]);
    for first_index in (scene.start_index..end).step_by(3) {
        let mut triangle = Vec::with_capacity(3);
        for position in first_index..first_index + 3 {
            let raw = scene
                .indices
                .get(position)
                .ok_or(GraphicsRefError::Geometry)?;
            if raw == scene.indices.restart() {
                return Err(GraphicsRefError::Geometry);
            }
            let vertex = i64::from(raw) + i64::from(scene.base_vertex);
            if !(0..vertex_count as i64).contains(&vertex) {
                return Err(GraphicsRefError::Geometry);
            }
            triangle.push(vertices[vertex as usize]);
        }
        let triangle: [VertexOutput; 3] = triangle
            .try_into()
            .expect("three indices make one triangle");
        let screen = triangle.map(|vertex| {
            let [x, y, z, _] = vertex.position;
            [
                (f64::from(x) + 1.0) * 0.5 * width as f64,
                (1.0 - f64::from(y)) * 0.5 * height as f64,
                f64::from(z),
            ]
        });
        let area = edge(screen[0], screen[1], screen[2]);
        if area == 0.0 {
            continue;
        }
        for y in 0..height {
            for x in 0..width {
                let centre = [x as f64 + 0.5, y as f64 + 0.5, 0.0];
                let weights = [
                    edge(screen[1], screen[2], centre),
                    edge(screen[2], screen[0], centre),
                    edge(screen[0], screen[1], centre),
                ];
                if weights.contains(&0.0) {
                    let others_inside = weights
                        .iter()
                        .filter(|&&weight| weight != 0.0)
                        .all(|&weight| (weight > 0.0) == (area > 0.0));
                    if others_inside {
                        return Err(GraphicsRefError::EdgeTie(x, y));
                    }
                    continue;
                }
                if !weights.iter().all(|&weight| (weight > 0.0) == (area > 0.0)) {
                    continue;
                }
                let barycentric = [weights[0] / area, weights[1] / area, weights[2] / area];
                let depth_value = (barycentric[0] * screen[0][2]
                    + barycentric[1] * screen[1][2]
                    + barycentric[2] * screen[2][2]) as f32;
                let mut attributes = [[0.0; 4]; 8];
                for attribute in 0..8 {
                    for component in 0..4 {
                        attributes[attribute][component] = (barycentric[0]
                            * f64::from(triangle[0].parameters[attribute][component])
                            + barycentric[1]
                                * f64::from(triangle[1].parameters[attribute][component])
                            + barycentric[2]
                                * f64::from(triangle[2].parameters[attribute][component]))
                            as f32;
                    }
                }
                let slot = y * width + x;
                if let Some(depth) = scene.depth {
                    let stored = stored_depth
                        .as_mut()
                        .expect("depth vector exists with state");
                    if !depth.compare.passes(depth_value, stored[slot]) {
                        continue;
                    }
                }
                let (fragment, exported_depth) = execute_pixel(
                    &pixel_program,
                    &PixelContext {
                        attributes: &attributes,
                        texture: scene.texture,
                    },
                    scene.constant_buffers,
                )?;
                let depth_value = exported_depth.unwrap_or(depth_value);
                if !(0.0..=1.0).contains(&depth_value) {
                    return Err(GraphicsRefError::Depth);
                }
                if let Some(depth) = scene.depth {
                    let stored = stored_depth
                        .as_mut()
                        .expect("depth vector exists with state");
                    // The depth test conceptually follows interpolation and
                    // shader depth export; test again when the shader replaced z.
                    if exported_depth.is_some() && !depth.compare.passes(depth_value, stored[slot])
                    {
                        continue;
                    }
                    if depth.write {
                        stored[slot] = depth_value;
                    }
                }
                color[slot] = fragment.map(byte_color);
            }
        }
    }
    Ok(RefTranslatedOutput {
        color,
        depth: stored_depth,
    })
}

// `RefIndices` methods are private to the indexed module; expose minimal local
// access through these trait-like helpers implemented here because both types
// are in the same crate and the index API is part of the bounded reference.
trait IndexAccess {
    fn len(self) -> usize;
    fn restart(self) -> u32;
    fn get(self, position: usize) -> Option<u32>;
}

impl IndexAccess for RefIndices<'_> {
    fn len(self) -> usize {
        match self {
            Self::U16(indices) => indices.len(),
            Self::U32(indices) => indices.len(),
        }
    }

    fn restart(self) -> u32 {
        match self {
            Self::U16(_) => u32::from(u16::MAX),
            Self::U32(_) => u32::MAX,
        }
    }

    fn get(self, position: usize) -> Option<u32> {
        match self {
            Self::U16(indices) => indices.get(position).map(|&index| u32::from(index)),
            Self::U32(indices) => indices.get(position).copied(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translated_mvp_texture_depth_scene_matches_analytic_pixels_at_512() {
        // One oversized background triangle plus two foreground triangles.
        // The foreground rectangle is 255 pixels wide and 256 pixels high, so
        // its diagonal never passes through a pixel centre in a 512x512 target.
        let positions = [
            [-2.0, -2.0, 0.5, 1.0],
            [6.0, -2.0, 0.5, 1.0],
            [-2.0, 6.0, 0.5, 1.0],
            [-1.0, -1.0, 0.25, 1.0],
            [0.9921875, -1.0, 0.25, 1.0],
            [-1.0, 1.0, 0.25, 1.0],
            [0.9921875, 1.0, 0.25, 1.0],
        ];
        let attributes = [
            [0.0, 1.0, 0.0, 1.0],
            [2.0, 1.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 1.0],
            [0.75, 0.75, 0.0, 1.0],
            [0.75, 0.75, 0.0, 1.0],
            [0.75, 0.75, 0.0, 1.0],
            [0.75, 0.75, 0.0, 1.0],
        ];
        let indices = [0_u16, 1, 2, 3, 4, 5, 5, 4, 6];
        let mut matrix = [0_u8; 256];
        for (index, value) in [
            0.5_f32, 0.0, 0.0, 0.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .iter()
        .enumerate()
        {
            matrix[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let texels = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let output = render_translated(&RefTranslatedScene {
            vertex_shader: include_bytes!("../../../fixtures/rdna2/x9-mvp-vs.bin"),
            pixel_shader: include_bytes!("../../../fixtures/rdna2/x9-sample-ps.bin"),
            extent: [512, 512],
            clear_color: [19, 43, 93, 251],
            positions: &positions,
            attributes: &attributes,
            indices: RefIndices::U16(&indices),
            start_index: 0,
            index_count: indices.len(),
            base_vertex: 0,
            texture: Some((&texels, 2, 2)),
            constant_buffers: &[RefConstantBuffer {
                slot: 0,
                bytes: &matrix,
            }],
            depth: Some(RefTranslatedDepth {
                clear: 1.0,
                compare: CompareFunction::Less,
                write: true,
            }),
        })
        .expect("execute translated scene on the CPU reference");

        assert_eq!(output.color.len(), 512 * 512);
        let depth = output.depth.as_ref().expect("depth output");
        let red = [255, 0, 0, 255];
        let green = [0, 255, 0, 255];
        let blue = [0, 0, 255, 255];
        let white = [255, 255, 255, 255];
        for y in 0..512 {
            for x in 0..512 {
                let foreground = (128..383).contains(&x) && (128..384).contains(&y);
                let expected = if foreground {
                    white
                } else if y < 256 {
                    if x < 256 { red } else { green }
                } else if x < 256 {
                    blue
                } else {
                    white
                };
                let slot = y * 512 + x;
                assert_eq!(output.color[slot], expected, "color at ({x}, {y})");
                assert_eq!(
                    depth[slot],
                    if foreground { 0.25 } else { 0.5 },
                    "depth at ({x}, {y})"
                );
            }
        }
    }
}
