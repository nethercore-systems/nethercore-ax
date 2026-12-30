//! Immediate convex targets use Parry support points without a face graph.
use super::{
    Body, BoxRay, Budget, Hit, INVALID, Op, Query, Result, UNSUPPORTED,
    solids::{self, BoxBounds},
};
use parry2d::query::RayCast as _;
use parry3d::{
    bounding_volume::{
        Aabb,
        details::{local_point_cloud_aabb_ref, point_cloud_aabb_ref},
    },
    math::Vector,
    query::RayCast as _,
    shape::SupportMap,
    utils::point_cloud_support_point,
};
use robust::{Coord, Coord3D, orient2d, orient3d};

// One fixed set of block bounds on the scan's stack, independent of the
// number of targets. Keep it out of the target enum and the replay image.
pub(super) struct Cloud {
    pub points: Vec<Vector>,
    blocks: [Aabb; 16],
}

impl Cloud {
    pub fn new(points: Vec<Vector>) -> Self {
        Self {
            points,
            blocks: [Aabb::new_invalid(); 16],
        }
    }

    fn width(&self) -> usize {
        self.points.len().div_ceil(self.blocks.len())
    }

    fn prepare(&mut self) {
        // Parry breaks equal projections by first vertex. Preserve its order.
        self.points
            .sort_unstable_by(|a, b| a.to_array().partial_cmp(&b.to_array()).unwrap());
        self.points.dedup();
        self.prepare_blocks();
    }

    fn prepare_blocks(&mut self) {
        let width = self.width();
        if width >= 8 {
            for (bounds, block) in self.blocks.iter_mut().zip(self.points.chunks(width)) {
                *bounds = local_point_cloud_aabb_ref(block);
            }
        }
    }
}

impl SupportMap for Cloud {
    fn local_support_point(&self, dir: Vector) -> Vector {
        let width = self.width();
        if width < 8 {
            return point_cloud_support_point(dir, &self.points);
        }
        let mut best = self.points[0];
        let mut score = best.dot(dir);
        let last = self.points.last().unwrap().dot(dir);
        let positive = dir.cmpge(Vector::ZERO);
        for (bounds, block) in self.blocks.iter().zip(self.points.chunks(width)) {
            // Monotone scalar products bound every point using the same f32
            // operations. An earlier tie wins, including ties with the last point.
            let upper = Vector::select(positive, bounds.maxs, bounds.mins).dot(dir);
            if upper <= score || upper < last {
                continue;
            }
            let candidate = point_cloud_support_point(dir, block);
            let dot = candidate.dot(dir);
            if dot.is_nan() {
                // Overflow can make a block's first point hide a later winner.
                return point_cloud_support_point(dir, &self.points);
            }
            if dot > score {
                best = candidate;
                score = dot;
            }
        }
        best
    }
}

impl parry2d::shape::SupportMap for Cloud {
    fn local_support_point(&self, dir: parry2d::math::Vector) -> parry2d::math::Vector {
        // Planar points and directions have z = 0. Share only storage and
        // the sorted support lookup. Every geometric query uses Parry2D.
        SupportMap::local_support_point(self, dir.extend(0.0)).truncate()
    }
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    D2(parry2d::math::Pose),
    D3(parry3d::math::Pose),
}

pub(super) struct Hull<'a> {
    pose: Placement,
    cloud: &'a mut Cloud,
    submitted: u32,
    prepared: bool,
}

impl<'a> Hull<'a> {
    pub fn new(pose: Placement, cloud: &'a mut Cloud) -> Result<Self> {
        if !spans_space(
            cloud.points.iter().copied(),
            matches!(pose, Placement::D2(_)),
        ) {
            return Err(INVALID);
        }
        Ok(Self {
            pose,
            submitted: cloud.points.len() as u32,
            cloud,
            prepared: false,
        })
    }

    pub fn baked(
        pose: parry3d::math::Pose,
        cloud: &'a mut Cloud,
        points: super::baked::Points<'_>,
        budget: &mut Budget,
    ) -> Result<Self> {
        let n = points.iter().len();
        budget.scratch(n * size_of::<Vector>())?;
        cloud.points.clear();
        cloud.points.reserve_exact(n);
        cloud.points.extend(points.iter());
        cloud.prepare_blocks();
        Ok(Self {
            pose: Placement::D3(pose),
            cloud,
            submitted: n as u32,
            prepared: true,
        })
    }

    fn bounds(&self) -> BoxBounds {
        let points = self.cloud.points.iter();
        match &self.pose {
            Placement::D2(p) => BoxBounds::D2(parry2d::bounding_volume::details::point_cloud_aabb(
                p,
                points.map(|v| v.truncate()),
            )),
            Placement::D3(p) => BoxBounds::D3(point_cloud_aabb_ref(p, points)),
        }
    }

    pub fn candidate(
        &self,
        query: &Query,
        cached: &mut Option<BoxBounds>,
        budget: &mut Budget,
    ) -> Result<bool> {
        let mut bounds = || -> Result<BoxBounds> {
            if let Some(b) = *cached {
                return Ok(b);
            }
            budget.charge(self.submitted)?;
            let b = self.bounds();
            *cached = Some(b);
            Ok(b)
        };
        Ok(match query {
            Query::Ray { ray, limit, .. } => match (bounds()?, ray) {
                (BoxBounds::D2(b), BoxRay::D2(r)) => b.cast_local_ray(r, *limit, true).is_some(),
                (BoxBounds::D3(b), BoxRay::D3(r)) => b.cast_local_ray(r, *limit, true).is_some(),
                _ => return Err(UNSUPPORTED),
            },
            Query::Volume {
                op: Op::Overlap,
                source,
                ..
            } => {
                let other = match self.pose {
                    Placement::D2(_) => {
                        let mut ball = None;
                        let (p, shape) = source.parts2(&mut ball)?;
                        BoxBounds::D2(shape.compute_aabb(&p))
                    }
                    Placement::D3(_) => {
                        let mut ball = None;
                        let (p, shape) = source.parts3(&mut ball)?;
                        BoxBounds::D3(shape.compute_aabb(&p))
                    }
                };
                bounds()?.intersects(other)
            }
            Query::Volume {
                op: Op::Sweep,
                path: Some(path),
                ..
            } => bounds()?.intersects(*path),
            // Ball casts have no path bounds. Separated targets must
            // participate in every distance ranking.
            Query::Volume {
                op: Op::Sweep | Op::Closest | Op::Distance,
                ..
            } => true,
            Query::Volume {
                op: Op::Contact, ..
            } => return Err(UNSUPPORTED),
        })
    }

    pub fn prepare(&mut self, two_tests: bool, budget: &mut Budget) -> Result<()> {
        // Keep the charge tied to submitted points, even for identical vertices.
        budget.charge(self.submitted * if two_tests { 4 } else { 2 })?;
        if !self.prepared {
            self.cloud.prepare();
            self.prepared = true;
        }
        Ok(())
    }

    pub fn ray(&self, ray: &BoxRay, limit: f32) -> Result<Option<(f32, [f32; 3])>> {
        macro_rules! cast {
            ($backend:ident, $pose:ident, $ray:ident) => {{
                use $backend::query::{details, gjk::VoronoiSimplex};
                details::local_ray_intersection_with_support_map_with_params(
                    self.cloud,
                    &mut VoronoiSimplex::new(),
                    &$ray.inverse_transform_by($pose),
                    limit,
                    true,
                )
                .map(|entry| {
                    let t = entry.time_of_impact;
                    let mut normal = [0.0; 3];
                    if t > 0.0 {
                        let n = ($pose.rotation * entry.normal).to_array();
                        normal[..n.len()].copy_from_slice(&n);
                    }
                    (t, normal)
                })
            }};
        }
        Ok(match (&self.pose, ray) {
            (Placement::D2(p), BoxRay::D2(r)) => cast!(parry2d, p, r),
            (Placement::D3(p), BoxRay::D3(r)) => cast!(parry3d, p, r),
            _ => return Err(UNSUPPORTED),
        })
    }

    pub fn hit(&self, op: Op, source: Body, motion: [f32; 3], hit: Hit) -> Result<Option<Hit>> {
        macro_rules! pair {
            ($backend:ident, $target:ident, $parts:ident, $gap:ident, $sweep:ident, $($i:literal),+) => {{
                use $backend::query::details;
                let mut ball = None;
                let (pose, shape) = source.$parts(&mut ball)?;
                let first = shape.as_support_map().ok_or(UNSUPPORTED)?;
                let relative = pose.inv_mul(&$target);
                if details::intersection_test_support_map_support_map(&relative, first, self.cloud) {
                    // No EPA or fabricated witnesses on an initial intersection.
                    return Ok(Some(hit));
                }
                if op.separation() {
                    let points = details::closest_points_support_map_support_map(
                        &relative, first, self.cloud, f32::MAX,
                    );
                    return solids::$gap(op, pose, $target, &relative, points, hit);
                }
                if op != Op::Sweep || motion == [0.0; 3] {
                    return Ok(None);
                }
                solids::$sweep(pose, &relative, first, self.cloud,
                    $backend::math::Vector::new($(motion[$i]),+), hit)
            }};
        }
        match self.pose {
            Placement::D2(p) => pair!(parry2d, p, parts2, gap2, sweep2, 0, 1),
            Placement::D3(p) => pair!(parry3d, p, parts3, gap3, sweep3, 0, 1, 2),
        }
    }
}

// Shared input validation for hull bases and indexed mesh faces.
pub(super) fn noncollinear(a: Vector, b: Vector, c: Vector) -> bool {
    [(0, 1), (0, 2), (1, 2)].into_iter().any(|(i, j)| {
        let project = |p: Vector| Coord { x: p[i], y: p[j] };
        orient2d(project(a), project(b), project(c)) != 0.0
    })
}

// Require three noncollinear points in the plane or four noncoplanar points
// in space. Exact predicates only validate the dimension.
pub(super) fn spans_space(mut points: impl Iterator<Item = Vector>, planar: bool) -> bool {
    // Validation precedes filtering, so choose a basis in input order.
    let Some(a) = points.next() else {
        return false;
    };
    let Some(b) = points.find(|&v| v != a) else {
        return false;
    };
    let Some(c) = points.find(|&v| noncollinear(a, b, v)) else {
        return false;
    };
    if planar {
        return true; // All z components are zero.
    }
    let xyz = |p: Vector| Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    };
    // Every earlier point was on the line through a and b.
    points.any(|p| orient3d(xyz(a), xyz(b), xyz(c), xyz(p)) != 0.0)
}

#[test]
fn support_preserves_sorted_ties_and_submitted_work() {
    // Dense integer grid gives many tied projections on faces and edges.
    let mut grid = Vec::new();
    for i in 0..216 {
        grid.push(Vector::new(
            (i % 6) as f32,
            (i / 6 % 6) as f32,
            (i / 36) as f32,
        ));
    }
    let mut sorted = grid.repeat(4);
    sorted.sort_unstable_by(|a, b| a.to_array().partial_cmp(&b.to_array()).unwrap());
    let mut points = sorted.clone();
    let mut seed = 17_u32;
    for _ in 0..8 {
        for i in (1..points.len()).rev() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            points.swap(i, seed as usize % (i + 1));
        }
        let meter = crate::host::Meter::budget(10_000);
        let mut budget = Budget::new(&meter);
        let mut input = Cloud::new(points.clone());
        let mut hull = Hull::new(Placement::D3(parry3d::math::Pose::IDENTITY), &mut input).unwrap();
        assert_eq!(hull.cloud.points, points);
        hull.prepare(false, &mut budget).unwrap();
        assert_eq!(hull.cloud.points.len(), grid.len());
        for dir in grid.iter().map(|p| *p - Vector::splat(2.0)) {
            assert_eq!(
                hull.cloud.local_support_point(dir),
                point_cloud_support_point(dir, &sorted)
            );
        }
        hull.prepare(true, &mut budget).unwrap();
        assert_eq!(budget.cost, 6 * sorted.len() as u32);
    }
}

#[test]
fn nonfinite_block_projection_keeps_parrys_first_winner() {
    let p = |x, y, z| Vector::new(x, y, z);
    let mut points: Vec<_> = (0..16).map(|z| p(-3.4e38, 0.0, z as f32)).collect();
    points.push(p(-3.0e38, -3.0e38, 0.0));
    points.push(Vector::ZERO);
    points.extend((18..256).map(|z| p(0.0, 1.0, z as f32)));
    let dir = p(3.0e38, -3.0e38, 0.0);
    assert!(points[16].dot(dir).is_nan());
    assert_eq!(point_cloud_support_point(dir, &points), Vector::ZERO);
    let mut cloud = Cloud::new(points);
    cloud.prepare();
    assert_eq!(cloud.local_support_point(dir), Vector::ZERO);
}
