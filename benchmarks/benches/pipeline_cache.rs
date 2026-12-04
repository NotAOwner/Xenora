// SPDX-License-Identifier: GPL-3.0-or-later

//! Pipeline-cache benchmark: cold MSL compile vs warm in-memory and archive caches.
//!
//! Run on an idle Apple Silicon machine with validation off:
//!
//! ```sh
//! MTL_DEBUG_LAYER=0 MTL_SHADER_VALIDATION=0 \
//!     cargo bench --locked -p xenora-benchmarks --bench pipeline_cache
//! ```
//!
//! Scenarios, all correctness-checked before timing:
//!
//! - compute: one kernel's first run (library + pipeline compile) versus warm
//!   runs served by the binding-aware pipeline cache;
//! - render: one graphics pass's first run versus warm runs served by the
//!   cached library and render pipeline;
//! - archive: a fresh context's first run after opening an `MTLBinaryArchive`
//!   recorded by an earlier context, compared with a cold context that has no
//!   archive;
//! - cold-msl: one first run per distinct kernel, as a distribution of compile
//!   costs.
//!
//! Numbers are local host observations with min/median/p95, not all-device
//! performance claims.

use std::hint::black_box;
use std::time::Instant;

use xenora_metal::{
    DepthState, GraphicsColorFormat, GraphicsColorTarget, GraphicsPass, GraphicsPassDraw,
    NativeCompute,
};

const WORDS: usize = 256;
const WARMUP: usize = 3;
const SAMPLES: usize = 15;
const COLD_SAMPLES: usize = 7;

const CLEAR_SOURCE: &str = r"
#include <metal_stdlib>
using namespace metal;
vertex float4 clear_vertex(uint id [[vertex_id]],
                           device const float4 *positions [[buffer(0)]]) {
    return positions[id];
}
fragment float4 clear_fragment() {
    return float4(0.0f, 0.0f, 0.0f, 1.0f);
}
";

fn kernel(rounds: u32) -> String {
    format!(
        r"
#include <metal_stdlib>
using namespace metal;
kernel void fixture(device const uint *input [[buffer(0)]],
                    device uint *output [[buffer(1)]],
                    uint id [[thread_position_in_grid]]) {{
    uint value = input[id] ^ (id * 0x9e3779b9u);
    for (uint round = 0u; round < {rounds}u; ++round) {{
        value ^= value << 13u;
        value ^= value >> 17u;
        value ^= value << 5u;
        value = value * 0x85ebca6bu + round;
    }}
    output[id] = value;
}}
"
    )
}

fn input() -> Vec<u32> {
    (0..WORDS)
        .map(|id| (id as u32).wrapping_mul(0xc2b2_ae35) ^ 0xdead_beef)
        .collect()
}

#[derive(Clone, Copy)]
struct Stats {
    min: f64,
    median: f64,
    p95: f64,
}

impl Stats {
    fn from_samples(mut samples: Vec<f64>) -> Self {
        samples.sort_by(|left, right| left.total_cmp(right));
        Self {
            min: samples[0],
            median: percentile(&samples, 0.5),
            p95: percentile(&samples, 0.95),
        }
    }
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    let last = sorted.len() - 1;
    let index = ((last as f64) * fraction).round() as usize;
    sorted[index.min(last)]
}

fn main() {
    let device = NativeCompute::new().expect("native Metal device");
    let labels = format!(
        "pipeline_cache device=\"{}\" macOS={} MTL_DEBUG_LAYER={} MTL_SHADER_VALIDATION={} \
         warmup={WARMUP} samples={SAMPLES} cold_samples={COLD_SAMPLES}",
        device.device_name(),
        macos_version(),
        std::env::var("MTL_DEBUG_LAYER").unwrap_or_else(|_| "unset".to_owned()),
        std::env::var("MTL_SHADER_VALIDATION").unwrap_or_else(|_| "unset".to_owned()),
    );
    println!("{labels}");

    compute_scenario(&device);
    render_scenario();
    archive_scenario();
    cold_msl_scenario();
}

fn compute_scenario(device: &NativeCompute) {
    let source = kernel(64);
    let words = input();
    let expected = device
        .run_words(&source, "fixture", &words)
        .expect("reference compute run");

    // Cold: a fresh context pays one library compile and one pipeline build.
    let mut cold = Vec::with_capacity(COLD_SAMPLES);
    for _ in 0..COLD_SAMPLES {
        let context = NativeCompute::new().expect("compute context");
        let started = Instant::now();
        let output = context
            .run_words(&source, "fixture", &words)
            .expect("cold compute run");
        cold.push(started.elapsed().as_secs_f64() * 1_000.0);
        assert_eq!(output, expected);
        let stats = context.cache_stats();
        assert_eq!(stats.library_misses, 1);
        assert_eq!(stats.pipeline_misses, 1);
    }

    // Warm: the same context reuses the pipeline without a library lookup.
    let context = NativeCompute::new().expect("warm compute context");
    for _ in 0..WARMUP {
        black_box(
            context
                .run_words(&source, "fixture", &words)
                .expect("warmup compute run"),
        );
    }
    let mut warm = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let started = Instant::now();
        let output = context
            .run_words(&source, "fixture", &words)
            .expect("warm compute run");
        warm.push(started.elapsed().as_secs_f64() * 1_000.0);
        assert_eq!(output, expected);
    }
    let stats = context.cache_stats();
    println!(
        "pipeline_cache scenario=compute cold_host_ms[{}] warm_host_ms[{}] \
         library_hits={} library_misses={} pipeline_hits={} pipeline_misses={}",
        summary(&cold),
        summary(&warm),
        stats.library_hits,
        stats.library_misses,
        stats.pipeline_hits,
        stats.pipeline_misses,
    );
}

fn render_scenario() {
    let draws = [GraphicsPassDraw {
        positions: [
            [-1.0, -1.0, 0.0, 1.0],
            [3.0, -1.0, 0.0, 1.0],
            [-1.0, 3.0, 0.0, 1.0],
        ],
        depth: DepthState::DISABLED,
    }];
    let targets = [GraphicsColorTarget {
        format: GraphicsColorFormat::Rgba8Unorm,
        clear: [0.0, 0.0, 0.0, 1.0],
    }];
    let pass = GraphicsPass {
        source: CLEAR_SOURCE,
        entries: ["clear_vertex", "clear_fragment"],
        width: 64,
        height: 64,
        color_targets: &targets,
        clear_depth: None,
        draws: &draws,
        vertex_constants: &[],
        fragment_constants: &[],
    };

    let mut cold = Vec::with_capacity(COLD_SAMPLES);
    for _ in 0..COLD_SAMPLES {
        let context = NativeCompute::new().expect("render context");
        let started = Instant::now();
        let output = context
            .render_graphics_pass(&pass)
            .expect("cold render pass");
        cold.push(started.elapsed().as_secs_f64() * 1_000.0);
        assert_eq!(output.colors[0].len(), 64 * 64 * 4);
        let stats = context.cache_stats();
        assert_eq!(stats.library_misses, 1);
        assert_eq!(stats.render_pipeline_misses, 1);
    }

    let context = NativeCompute::new().expect("warm render context");
    for _ in 0..WARMUP {
        black_box(
            context
                .render_graphics_pass(&pass)
                .expect("warmup render pass"),
        );
    }
    let mut warm = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let started = Instant::now();
        let output = context
            .render_graphics_pass(&pass)
            .expect("warm render pass");
        warm.push(started.elapsed().as_secs_f64() * 1_000.0);
        assert_eq!(output.colors[0].len(), 64 * 64 * 4);
    }
    let stats = context.cache_stats();
    println!(
        "pipeline_cache scenario=render cold_host_ms[{}] warm_host_ms[{}] \
         library_hits={} library_misses={} render_pipeline_hits={} render_pipeline_misses={}",
        summary(&cold),
        summary(&warm),
        stats.library_hits,
        stats.library_misses,
        stats.render_pipeline_hits,
        stats.render_pipeline_misses,
    );
}

fn archive_scenario() {
    let source = kernel(96);
    let words = input();
    let path = std::env::temp_dir().join(format!(
        "xenora-pipeline-cache-{}.metallib",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);

    let expected = {
        let reference = NativeCompute::new().expect("archive reference context");
        reference
            .run_words(&source, "fixture", &words)
            .expect("archive reference run")
    };

    // Record the compiled function into a serialized archive using a context
    // that has not cached this source yet.
    {
        let recorder = NativeCompute::new().expect("archive recorder");
        let archive = recorder
            .create_binary_archive(Some(&path))
            .expect("create archive");
        recorder
            .attach_binary_archive(archive)
            .expect("attach archive");
        let recorded = recorder
            .run_words(&source, "fixture", &words)
            .expect("archive-recorded run");
        assert_eq!(recorded, expected);
        let written = recorder
            .save_binary_archive(&path)
            .expect("save archive")
            .expect("attached archive");
        assert!(written > 0);
    }

    // Cold context with no archive for the same source.
    let cold_context = NativeCompute::new().expect("cold archive context");
    let started = Instant::now();
    let cold_output = cold_context
        .run_words(&source, "fixture", &words)
        .expect("cold no-archive run");
    let cold = started.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(cold_output, expected);

    // A fresh context searching the serialized archive.
    let archive_context = NativeCompute::new().expect("archive context");
    let archive = archive_context
        .open_binary_archive(&path)
        .expect("open archive");
    archive_context
        .attach_binary_archive(archive)
        .expect("attach opened archive");
    let started = Instant::now();
    let archive_output = archive_context
        .run_words(&source, "fixture", &words)
        .expect("archive warm run");
    let warm = started.elapsed().as_secs_f64() * 1_000.0;
    assert_eq!(archive_output, expected);
    let stats = archive_context
        .binary_archive_stats()
        .expect("attached archive stats");
    assert_eq!(stats.archive_lookups, 1);
    assert_eq!(stats.recorded_functions, 1);

    println!(
        "pipeline_cache scenario=archive file_bytes={} cold_no_archive_host_ms={cold:.3} \
         warm_archive_host_ms={warm:.3} archive_lookups={} recorded_functions={}",
        std::fs::metadata(&path).map_or(0, |meta| meta.len()),
        stats.archive_lookups,
        stats.recorded_functions,
    );
    let _ = std::fs::remove_file(&path);
}

fn cold_msl_scenario() {
    let words = input();
    let mut times = Vec::with_capacity(COLD_SAMPLES);
    for round in 0..COLD_SAMPLES {
        let source = kernel(48 + round as u32 * 16);
        let context = NativeCompute::new().expect("cold MSL context");
        let started = Instant::now();
        black_box(
            context
                .run_words(&source, "fixture", &words)
                .expect("cold MSL run"),
        );
        times.push(started.elapsed().as_secs_f64() * 1_000.0);
    }
    println!(
        "pipeline_cache scenario=cold-msl distinct_kernels={COLD_SAMPLES} host_ms[{}]",
        summary(&times)
    );
}

fn summary(samples: &[f64]) -> String {
    let stats = Stats::from_samples(samples.to_vec());
    format!(
        "min={:.3} median={:.3} p95={:.3}",
        stats.min, stats.median, stats.p95
    )
}

fn macos_version() -> String {
    std::process::Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_else(|| "unknown".to_owned())
}
