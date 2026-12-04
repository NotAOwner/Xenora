// SPDX-License-Identifier: GPL-3.0-or-later

//! An original PE32+ guest renders three frames of a shadowed, instanced,
//! textured scene on the synthetic frame pipeline
//! (`fixtures/pe/frame-scene.c`).
//!
//! Every pixel is checked against a ray caster written here from the scene's
//! description, which shares nothing with the rasterisers. Pixels whose
//! sub-pixel neighbourhood or shadow boundary is ambiguous are excluded, and
//! their share is bounded; every other channel must be within one step of
//! 1/255. On Metal the frames are also compared with the software reference:
//! all but a bounded number of edge pixels must agree within two steps.

use std::sync::Arc;

use xenora_loader::services::{MockClock, ServicesState, register_standard_services};
use xenora_loader::startup::{StartupLayout, run_synthetic_startup};
use xenora_loader::{ExitReason, ImportRegistry};

const GUEST: &[u8] = include_bytes!("../../../fixtures/pe/frame-scene.exe");
const IMAGE_BASE: u64 = 0x1_4000_0000;
const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;
const FRAMES: usize = 3;
/// Share of the offscreen pixels the ray caster may leave undecided.
const MAX_AMBIGUOUS_SHARE: f64 = 0.08;
/// Pixels of a 1280 by 720 Metal frame that may differ from the reference by
/// more than two steps: edge pixels where the rasterisers' sub-pixel
/// precision decides coverage differently.
#[cfg(feature = "gpu-tests")]
const MAX_DIVERGENT_PIXELS: usize = 200;

type Vector = [f64; 3];

fn sub(a: Vector, b: Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn along(a: Vector, b: Vector, t: f64) -> Vector {
    [a[0] + b[0] * t, a[1] + b[1] * t, a[2] + b[2] * t]
}

fn normalize(a: Vector) -> Vector {
    let length = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    a.map(|value| value / length)
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A cube: its centre, half size and instance tint.
struct Cube {
    centre: Vector,
    half: f64,
    tint: [f64; 3],
}

/// The cubes of each frame, centres including the SV_InstanceID step of 0.35
/// along x.
fn cubes(frame: usize) -> [Cube; 3] {
    let records: [[(Vector, f64); 3]; FRAMES] = [
        [
            ([-2.4, 0.6, 0.4], 0.6),
            ([-0.25, 0.45, -0.9], 0.45),
            ([1.6, 0.8, 1.2], 0.8),
        ],
        [
            ([-2.4, 0.6, 0.4], 0.6),
            ([-0.25, 1.25, -0.9], 0.45),
            ([1.3, 0.8, 1.2], 0.8),
        ],
        [
            ([-1.8, 0.6, 0.9], 0.6),
            ([-0.25, 0.45, -0.9], 0.45),
            ([1.6, 1.4, 1.2], 0.8),
        ],
    ];
    std::array::from_fn(|instance| {
        let (offset, half) = records[frame][instance];
        Cube {
            centre: [offset[0] + 0.35 * instance as f64, offset[1], offset[2]],
            half,
            tint: if instance == 2 {
                [1.0, 0.8, 0.6]
            } else {
                [1.0, 1.0, 1.0]
            },
        }
    })
}

/// Colour of the face the ray entered: axis and the side it faces.
fn face_colour(axis: usize, positive: bool) -> [f64; 3] {
    match (axis, positive) {
        (0, true) => [210.0, 60.0, 60.0],
        (0, false) => [60.0, 210.0, 60.0],
        (1, true) => [235.0, 235.0, 90.0],
        (1, false) => [90.0, 90.0, 235.0],
        (2, true) => [200.0, 100.0, 220.0],
        _ => [80.0, 200.0, 210.0],
    }
}

/// The distance along the ray to a cube, with the face it enters.
fn hit_cube(eye: Vector, direction: Vector, cube: &Cube) -> Option<(f64, usize, bool)> {
    let mut near = f64::NEG_INFINITY;
    let mut far = f64::INFINITY;
    let mut face = (0, false);
    for axis in 0..3 {
        let low = (cube.centre[axis] - cube.half - eye[axis]) / direction[axis];
        let high = (cube.centre[axis] + cube.half - eye[axis]) / direction[axis];
        let (entry, exit) = (low.min(high), low.max(high));
        if entry > near {
            near = entry;
            // A ray moving towards negative values enters the positive face.
            face = (axis, direction[axis] < 0.0);
        }
        far = far.min(exit);
    }
    (near <= far && near > 0.0).then_some((near, face.0, face.1))
}

/// The ground texel at `(x, z)` in `frame`: a 16 by 16 checker at level 0,
/// whose first quadrant the frame rewrote, or the 8 by 8 level 1 in frame 1.
fn ground_texel(frame: usize, x: f64, z: f64) -> [f64; 3] {
    let level = usize::from(frame == 1);
    let size = 16 >> level;
    let column = (((x + 5.0) / 10.0 * size as f64).floor() as i64).rem_euclid(size) as usize;
    let row = (((z + 5.0) / 10.0 * size as f64).floor() as i64).rem_euclid(size) as usize;
    if level == 0 && column < 8 && row < 8 {
        return [
            [10.0, 200.0, 200.0],
            [250.0, 120.0, 0.0],
            [0.0, 90.0, 250.0],
        ][frame];
    }
    let checker = [
        [[240.0, 240.0, 240.0], [40.0, 40.0, 40.0]],
        [[240.0, 200.0, 40.0], [40.0, 40.0, 200.0]],
    ];
    checker[level][(column + row) % 2]
}

/// The colour along a ray through offscreen coordinates `(x, y)`; `grow`
/// widens the shadow footprints to probe their boundaries.
fn cast(frame: usize, x: f64, y: f64, grow: f64) -> [f64; 3] {
    let yaw = [0.0f64, 20.0, -25.0][frame].to_radians();
    let eye = [7.0 * yaw.sin(), 4.0, -7.0 * yaw.cos()];
    let forward = normalize(sub([0.0, 0.25, 0.0], eye));
    let right = normalize(cross([0.0, 1.0, 0.0], forward));
    let up = cross(forward, right);
    let spread = 25.0f64.to_radians().tan();
    let ndc_x = x / 640.0 * 2.0 - 1.0;
    let ndc_y = 1.0 - y / 360.0 * 2.0;
    let direction = along(
        along(forward, right, ndc_x * spread * 16.0 / 9.0),
        up,
        ndc_y * spread,
    );
    let cubes = cubes(frame);
    let nearest = cubes
        .iter()
        .filter_map(|cube| hit_cube(eye, direction, cube).map(|hit| (hit, cube)))
        .min_by(|a, b| a.0.0.total_cmp(&b.0.0));
    let ground = (direction[1] < 0.0).then(|| -eye[1] / direction[1]);
    if let Some(((distance, axis, positive), cube)) = nearest
        && ground.is_none_or(|floor| distance < floor)
    {
        let colour = face_colour(axis, positive);
        return std::array::from_fn(|i| colour[i] * cube.tint[i]);
    }
    if let Some(distance) = ground {
        let point = along(eye, direction, distance);
        if point[0].abs() <= 5.0 && point[2].abs() <= 5.0 {
            let colour = ground_texel(frame, point[0], point[2]);
            // The light looks straight down: the ground under a cube is in
            // shadow.
            let shadowed = cubes.iter().any(|cube| {
                (point[0] - cube.centre[0]).abs() < cube.half + grow
                    && (point[2] - cube.centre[2]).abs() < cube.half + grow
            });
            return colour.map(|channel| if shadowed { channel * 0.5 } else { channel });
        }
    }
    [30.0, 60.0, 90.0]
}

/// The expected offscreen colour of a pixel, or `None` where its
/// neighbourhood disagrees.
fn expected(frame: usize, column: usize, row: usize) -> Option<[f64; 3]> {
    let (x, y) = (column as f64 + 0.5, row as f64 + 0.5);
    let centre = cast(frame, x, y, 0.0);
    let probes = [
        cast(frame, x - 0.75, y - 0.75, 0.0),
        cast(frame, x + 0.75, y - 0.75, 0.0),
        cast(frame, x - 0.75, y + 0.75, 0.0),
        cast(frame, x + 0.75, y + 0.75, 0.0),
        // Two shadow-map texels either way.
        cast(frame, x, y, 0.04),
        cast(frame, x, y, -0.04),
    ];
    probes
        .iter()
        .all(|probe| *probe == centre)
        .then_some(centre)
}

/// Check one frame against the ray caster.
fn check_frame(frame: usize, pixels: &[u8], backend: &str) {
    let mut ambiguous = 0usize;
    let mut wrong = Vec::new();
    // The composite point-samples the 640 by 360 scene, so each scene pixel
    // is a 2 by 2 block of the screen.
    for row in 0..HEIGHT / 2 {
        for column in 0..WIDTH / 2 {
            let Some(colour) = expected(frame, column, row) else {
                ambiguous += 1;
                continue;
            };
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let at = ((row * 2 + dy) * WIDTH + column * 2 + dx) * 4;
                let actual = &pixels[at..at + 4];
                let close = (0..3).all(|i| (f64::from(actual[i]) - colour[i]).abs() <= 1.0);
                if !close || actual[3] != 255 {
                    wrong.push((column * 2 + dx, row * 2 + dy, actual.to_vec(), colour));
                }
            }
        }
    }
    let share = ambiguous as f64 / (WIDTH * HEIGHT / 4) as f64;
    println!("{backend} frame {frame}: {share:.4} of the scene undecided");
    assert!(
        share < MAX_AMBIGUOUS_SHARE,
        "{share} of frame {frame} undecided"
    );
    assert!(
        wrong.is_empty(),
        "{backend} frame {frame}: {} wrong pixels, first {:?}",
        wrong.len(),
        &wrong[..wrong.len().min(4)]
    );
}

/// Run the guest and return its three frames after checking its report.
fn run_guest(state: &Arc<ServicesState>, backend: u64) -> Vec<Vec<u8>> {
    let mut registry = ImportRegistry::new();
    register_standard_services(&mut registry, Arc::clone(state));
    let outcome = run_synthetic_startup(
        GUEST,
        StartupLayout {
            image_base: IMAGE_BASE,
            stack_top: 0x2_0001_0000,
            tls_base: 0x3_0000_0000,
        },
        registry,
        5_000_000,
    )
    .expect("start the original frame scene guest");
    assert_eq!(outcome.execution.exit_reason, ExitReason::ProcessExit(0));
    let section = outcome
        .image
        .pe
        .sections
        .iter()
        .find(|section| section.name == ".frame")
        .expect("guest report section");
    let mut report = [0; 168];
    outcome
        .image
        .memory
        .read_bytes(IMAGE_BASE + u64::from(section.virtual_address), &mut report)
        .expect("read the report");
    let word = |offset: usize| u64::from_le_bytes(report[offset..offset + 8].try_into().unwrap());
    assert_eq!(word(0), 0x0000_0003_4d41_5246, "magic and frame count");
    assert_eq!(word(8), 4, "final fence value");
    // Backend, submissions, passes, draws, uploaded, read back.
    assert_eq!(
        [word(40), word(48), word(56), word(64)],
        [backend, 3, 9, 12]
    );
    assert_eq!(word(80), (FRAMES * FRAME_BYTES) as u64);
    // Only the three readback buffers remain.
    assert_eq!(
        [word(104), word(112), word(120), word(128), word(152)],
        [0, (FRAMES * FRAME_BYTES) as u64, 0, 0, 3]
    );
    (0..FRAMES)
        .map(|frame| {
            let mut pixels = vec![0; FRAME_BYTES];
            outcome
                .image
                .memory
                .read_bytes(word(16 + frame * 8), &mut pixels)
                .expect("read a frame");
            pixels
        })
        .collect()
}

fn services() -> Arc<ServicesState> {
    Arc::new(ServicesState::new(Arc::new(MockClock::new(0))))
}

#[test]
fn the_guest_scene_matches_the_ray_caster_on_the_reference() {
    let frames = run_guest(&services(), 0);
    for (index, frame) in frames.iter().enumerate() {
        check_frame(index, frame, "reference");
    }
    assert!(
        frames[0] != frames[1] && frames[1] != frames[2],
        "the scene animates"
    );
    assert_eq!(frames, run_guest(&services(), 0), "deterministic");
}

#[cfg(all(feature = "gpu-tests", target_arch = "aarch64", target_os = "macos"))]
#[test]
fn the_guest_scene_matches_the_ray_caster_and_reference_on_metal() {
    use xenora_loader::graphics::{FenceOperation, GraphicsError, NativeFence};
    use xenora_metal::{MetalFrameBackend, NativeCompute};

    let metal = || {
        let gpu = Arc::new(NativeCompute::new().expect("native Metal device"));
        let state = services();
        {
            let mut graphics = state.graphics.lock().expect("graphics");
            graphics.set_metal_backend(|_, _, _| {
                Err(GraphicsError::Unsupported("the legacy path is not used"))
            });
            let fences = Arc::clone(&gpu);
            graphics
                .set_native_fence_factory(move |initial| {
                    let failed = |error: xenora_metal::MetalError| {
                        GraphicsError::BackendError(error.to_string())
                    };
                    let fence = fences.new_render_fence(initial).map_err(failed)?;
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
                        .map_err(failed)
                    });
                    Ok(adapter)
                })
                .expect("fence factory");
            graphics
                .set_frame_backend(MetalFrameBackend::new(&gpu).expect("frame backend"))
                .expect("install");
        }
        run_guest(&state, 1)
    };
    let native = metal();
    for (index, frame) in native.iter().enumerate() {
        check_frame(index, frame, "Metal");
    }
    assert_eq!(native, metal(), "deterministic");
    let reference = run_guest(&services(), 0);
    for (index, (actual, expected)) in native.iter().zip(&reference).enumerate() {
        let mut divergent = 0usize;
        let mut worst = 0u8;
        for (a, e) in actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0)
        {
            let difference = (0..4).map(|i| a[i].abs_diff(e[i])).max().unwrap_or(0);
            if difference > 2 {
                divergent += 1;
            } else {
                worst = worst.max(difference);
            }
        }
        println!("frame {index}: {divergent} divergent pixels, otherwise at most {worst}");
        assert!(
            divergent <= MAX_DIVERGENT_PIXELS,
            "frame {index}: {divergent} pixels differ from the reference"
        );
    }
}
