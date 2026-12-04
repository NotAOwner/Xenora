// SPDX-License-Identifier: GPL-3.0-or-later

//! Independent CPU reference for the Metal ray tracing tests.
//!
//! It shares no code or types with `xenora_metal::raytracing`. Triangles are
//! moved into world space (traversal on the GPU moves the ray into object space
//! instead) and intersected with the Möller–Trumbore algorithm in binary64.
//! Barycentric weights `u` and `v` belong to triangle vertices 1 and 2.
//!
//! A ray whose answer depends on rounding is marked ambiguous: it passes within
//! a margin of a triangle edge or of an interval limit, grazes a triangle, or
//! has two hits at nearly the same parameter. Exact comparisons are made only on
//! the other rays.

/// Barycentric distance from an edge below which a ray is ambiguous.
const EDGE_MARGIN: f64 = 1.0e-4;
/// Distance in ray parameter, relative to `max(1, |t|)`, below which an interval
/// limit or a second hit makes a ray ambiguous.
const PARAMETER_MARGIN: f64 = 1.0e-4;
/// Sine of the angle between ray and triangle plane below which a candidate is
/// too poorly conditioned to compare.
const GRAZING_SINE: f64 = 1.0e-3;

#[derive(Clone, Debug)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub opaque: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub mesh: usize,
    /// Row-major 3x4 object-to-world transform.
    pub rows: [[f32; 4]; 3],
    pub mask: u8,
    pub force_opaque: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Query {
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub t_min: f32,
    pub t_max: f32,
    pub mask: u8,
    /// Ignore triangles that are not effectively opaque.
    pub opaque_only: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Intersection {
    pub distance: f64,
    pub primitive: u32,
    pub instance: u32,
    pub u: f64,
    pub v: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Answer {
    pub closest: Option<Intersection>,
    pub ambiguous: bool,
}

/// Closest intersection of a ray with every placed triangle, by exhaustive search.
pub fn solve(meshes: &[Mesh], placements: &[Placement], query: &Query) -> Answer {
    let origin = query.origin.map(f64::from);
    let direction = query.direction.map(f64::from);
    let t_min = f64::from(query.t_min);
    let t_max = f64::from(query.t_max);
    let mut hits: Vec<Intersection> = Vec::new();
    // Ray parameters of candidates whose acceptance rounding could change.
    let mut doubtful: Vec<f64> = Vec::new();

    for (instance, placement) in placements.iter().enumerate() {
        let mesh = &meshes[placement.mesh];
        let hidden = placement.mask & query.mask == 0;
        let filtered = query.opaque_only && !mesh.opaque && !placement.force_opaque;
        if hidden || filtered {
            continue;
        }
        for (primitive, corners) in mesh.triangles.iter().enumerate() {
            let [a, b, c] =
                corners.map(|corner| place(&placement.rows, mesh.positions[corner as usize]));
            let edge1 = subtract(b, a);
            let edge2 = subtract(c, a);
            let normal = cross(edge1, edge2);
            if length(normal) == 0.0 {
                continue;
            }
            let p = cross(direction, edge2);
            let determinant = dot(edge1, p);
            let offset = subtract(origin, a);
            if determinant == 0.0 {
                // A parallel ray misses unless it lies in the triangle's plane.
                if dot(offset, normal).abs() / length(normal) <= PARAMETER_MARGIN {
                    doubtful.push(t_min);
                }
                continue;
            }
            let u = dot(offset, p) / determinant;
            let q = cross(offset, edge1);
            let v = dot(direction, q) / determinant;
            let t = dot(edge2, q) / determinant;
            let smallest_weight = u.min(v).min(1.0 - u - v);
            let sine = determinant.abs() / (length(direction) * length(normal));
            if sine < GRAZING_SINE {
                if smallest_weight > -0.1 && t > t_min - 1.0 && t < t_max + 1.0 {
                    doubtful.push(t);
                }
                continue;
            }
            let slack = PARAMETER_MARGIN * t.abs().max(1.0);
            let on_edge =
                smallest_weight.abs() <= EDGE_MARGIN && t >= t_min - slack && t <= t_max + slack;
            let on_limit = smallest_weight >= -EDGE_MARGIN
                && ((t - t_min).abs() <= slack || (t - t_max).abs() <= slack);
            if on_edge || on_limit {
                doubtful.push(t);
            }
            if smallest_weight >= 0.0 && t >= t_min && t <= t_max {
                hits.push(Intersection {
                    distance: t,
                    primitive: primitive as u32,
                    instance: instance as u32,
                    u,
                    v,
                });
            }
        }
    }

    hits.sort_by(|left, right| left.distance.total_cmp(&right.distance));
    let closest = hits.first().copied();
    let horizon = closest.map_or(f64::INFINITY, |hit| {
        hit.distance + PARAMETER_MARGIN * hit.distance.abs().max(1.0)
    });
    let tie = hits.get(1).is_some_and(|second| second.distance <= horizon);
    Answer {
        closest,
        ambiguous: tie || doubtful.iter().any(|&t| t <= horizon),
    }
}

fn place(rows: &[[f32; 4]; 3], point: [f32; 3]) -> [f64; 3] {
    rows.map(|row| {
        let [x, y, z, translation] = row.map(f64::from);
        x * f64::from(point[0]) + y * f64::from(point[1]) + z * f64::from(point[2]) + translation
    })
}

fn subtract(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
