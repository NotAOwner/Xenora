// SPDX-License-Identifier: GPL-3.0-or-later

//! The fixture render passes build one pipeline per distinct state, reuse it,
//! and draw the same pixels from a cached pipeline as from a fresh one.
//!
//! The expected pixels are derived by hand from the blend equations.

use xenora_metal::{
    BlendDraw, BlendFactor, BlendOperation, BlendPass, BlendState, ColorWriteMask, DepthCompare,
    DepthDraw, DepthFill, DepthPass, DepthState, NativeCompute,
};

/// Covers the whole viewport at depth one half.
const TRIANGLE: [[f32; 4]; 3] = [
    [-1.0, 1.0, 0.5, 1.0],
    [3.0, 1.0, 0.5, 1.0],
    [-1.0, -3.0, 0.5, 1.0],
];

const SOURCE: &str = r"
#include <metal_stdlib>
using namespace metal;
vertex float4 cover(uint id [[vertex_id]], constant float4 *positions [[buffer(0)]]) {
    return positions[id];
}
fragment float4 solid() {
    return float4(0.0, 1.0, 0.0, 1.0);
}
";

fn counts(gpu: &NativeCompute) -> (u64, u64) {
    let stats = gpu.cache_stats();
    (stats.render_pipeline_misses, stats.render_pipeline_hits)
}

#[test]
fn blend_pipelines_are_cached_by_their_exact_state() {
    let gpu = NativeCompute::new().expect("native Metal device");
    let additive = BlendState {
        source_rgb: BlendFactor::One,
        destination_rgb: BlendFactor::One,
        rgb_operation: BlendOperation::Add,
        source_alpha: BlendFactor::One,
        destination_alpha: BlendFactor::Zero,
        alpha_operation: BlendOperation::Add,
    };
    let red_only = ColorWriteMask {
        red: true,
        green: false,
        blue: false,
        alpha: false,
    };
    let draw = |blend, write_mask| BlendDraw {
        positions: TRIANGLE,
        color: [200, 100, 50, 128],
        blend,
        write_mask,
    };
    let draws = [
        draw(None, ColorWriteMask::ALL),
        draw(Some(additive), ColorWriteMask::ALL),
        draw(None, red_only),
    ];
    let pass = BlendPass {
        extent: [4, 4],
        clear_color: [10, 20, 30, 255],
        draws: &draws,
    };
    // Replace, then add the source to itself with saturation, then replace
    // only red.
    let expected = [200, 200, 100, 128].repeat(16);
    assert_eq!(gpu.render_blend(&pass).expect("first pass"), expected);
    assert_eq!(counts(&gpu), (3, 0));
    assert_eq!(gpu.render_blend(&pass).expect("cached pass"), expected);
    assert_eq!(counts(&gpu), (3, 3));
}

#[test]
fn depth_and_triangle_pipelines_are_reused_with_equal_pixels() {
    let gpu = NativeCompute::new().expect("native Metal device");
    let draws = [DepthDraw {
        positions: TRIANGLE,
        fill: DepthFill::Flat([7, 8, 9, 255]),
        depth: DepthState {
            compare: DepthCompare::Less,
            write: true,
        },
    }];
    let pass = DepthPass {
        extent: [4, 4],
        clear_color: [0, 0, 0, 255],
        clear_depth: Some(1.0),
        draws: &draws,
        texture: None,
    };
    let first = gpu.render_depth(&pass).expect("first depth pass");
    assert_eq!(first.color, [7, 8, 9, 255].repeat(16));
    assert_eq!(first.depth, Some(vec![0.5; 16]));
    // The flat and the textured pipeline of the pass.
    assert_eq!(counts(&gpu), (2, 0));
    assert_eq!(gpu.render_depth(&pass).expect("cached depth pass"), first);
    assert_eq!(counts(&gpu), (2, 2));
    // Without a depth attachment the same stages need another pipeline.
    let flat = [DepthDraw {
        depth: DepthState::DISABLED,
        ..draws[0]
    }];
    let colour_only = DepthPass {
        clear_depth: None,
        draws: &flat,
        ..pass
    };
    assert_eq!(
        gpu.render_depth(&colour_only).expect("colour only").color,
        first.color
    );
    assert_eq!(counts(&gpu), (4, 2));

    let triangle = |gpu: &NativeCompute| {
        gpu.render_rgba8(
            SOURCE,
            ["cover", "solid"],
            &TRIANGLE,
            &[[0.0; 4]; 3],
            [4, 4],
            [0, 0, 0, 255],
        )
        .expect("triangle")
    };
    let drawn = triangle(&gpu);
    assert_eq!(drawn, [0, 255, 0, 255].repeat(16));
    assert_eq!(counts(&gpu), (5, 2));
    assert_eq!(triangle(&gpu), drawn);
    assert_eq!(counts(&gpu), (5, 3));
    assert_eq!(
        triangle(&NativeCompute::new().expect("fresh context")),
        drawn
    );
}
