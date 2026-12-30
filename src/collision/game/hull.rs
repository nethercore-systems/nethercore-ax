//! Immediate 3D hulls need only support points. Keep Parry's exact
//! ConvexPolyhedron support lookup without building its face graph.
use super::{Body, BoxRay, Budget, Hit, INVALID, Op, Query, Result, UNSUPPORTED, solids};
use parry3d::{
    bounding_volume::{
        Aabb, BoundingVolume,
        details::{local_point_cloud_aabb_ref, point_cloud_aabb_ref},
    },
    math::{Pose, Vector},
    query::{RayCast, details, gjk::VoronoiSimplex},
    shape::{Ball, Shape, SupportMap},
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

pub(super) struct Hull<'a> {
    pose: Pose,
    cloud: &'a mut Cloud,
    submitted: u32,
    prepared: bool,
}

impl<'a> Hull<'a> {
    pub fn new(center: [f32; 3], q: [f32; 4], cloud: &'a mut Cloud) -> Result<Self> {
        let pose = solids::pose3(center, q)?;
        if !spans_volume(&cloud.points) {
            return Err(INVALID);
        }
        Ok(Self {
            pose,
            submitted: cloud.points.len() as u32,
            cloud,
            prepared: false,
        })
    }

    // Rays, overlaps and sweeps of boxes and capsules use the same world
    // bounds for a selected hull. Ball sweeps keep their direct cast.
    pub fn candidate(
        &self,
        query: &Query,
        cached: &mut Option<Aabb>,
        budget: &mut Budget,
    ) -> Result<bool> {
        let mut bounds = || -> Result<Aabb> {
            if let Some(b) = *cached {
                return Ok(b);
            }
            budget.charge(self.submitted)?;
            let b = point_cloud_aabb_ref(&self.pose, self.cloud.points.iter());
            *cached = Some(b);
            Ok(b)
        };
        Ok(match query {
            Query::Ray {
                ray: BoxRay::D3(ray),
                limit,
                ..
            } => bounds()?.cast_local_ray(ray, *limit, true).is_some(),
            Query::Volume {
                op: Op::Overlap,
                source,
                ..
            } => {
                let other = match source {
                    Body::Box(p, shape) => shape.compute_aabb(p),
                    Body::Capsule3(c, shape) => shape.compute_aabb(&Pose::from_translation(*c)),
                    Body::Ball(b) => Ball::new(b.radius)
                        .compute_aabb(&Pose::from_translation(Vector::from_array(b.center))),
                    Body::Rect(..) | Body::Capsule2(..) => return Err(UNSUPPORTED),
                };
                bounds()?.intersects(&other)
            }
            Query::Volume {
                op: Op::Sweep,
                path: Some(solids::BoxBounds::D3(path)),
                ..
            } => bounds()?.intersects(path),
            Query::Volume {
                op: Op::Sweep,
                source: Body::Ball(_),
                ..
            } => true,
            _ => return Err(UNSUPPORTED),
        })
    }

    pub fn prepare(&mut self, sweep: bool, budget: &mut Budget) -> Result<()> {
        // Keep the charge tied to submitted points, even for identical vertices.
        budget.charge(self.submitted * if sweep { 4 } else { 2 })?;
        if !self.prepared {
            self.cloud.prepare();
            self.prepared = true;
        }
        Ok(())
    }

    pub fn ray(&self, ray: &BoxRay, limit: f32) -> Result<Option<(f32, [f32; 3])>> {
        let BoxRay::D3(ray) = ray else {
            return Err(UNSUPPORTED);
        };
        Ok(
            details::local_ray_intersection_with_support_map_with_params(
                self.cloud,
                &mut VoronoiSimplex::new(),
                &ray.inverse_transform_by(&self.pose),
                limit,
                true,
            )
            .map(|entry| {
                let t = entry.time_of_impact;
                let normal = if t == 0.0 {
                    Vector::ZERO
                } else {
                    self.pose.rotation * entry.normal
                };
                (t, normal.to_array())
            }),
        )
    }

    pub fn hit(&self, op: Op, source: Body, motion: [f32; 3], hit: Hit) -> Result<Option<Hit>> {
        let ball;
        let (pose, shape): (Pose, &dyn SupportMap) = match &source {
            Body::Box(p, b) => (*p, b),
            Body::Capsule3(c, b) => (Pose::from_translation(*c), b),
            Body::Ball(b) => {
                ball = Ball::new(b.radius);
                (Pose::from_translation(Vector::from_array(b.center)), &ball)
            }
            _ => return Err(UNSUPPORTED),
        };
        let relative = pose.inv_mul(&self.pose);
        if details::intersection_test_support_map_support_map(&relative, shape, self.cloud) {
            // No EPA or fabricated witnesses on an initial intersection.
            return Ok(Some(hit));
        }
        if op != Op::Sweep || motion == [0.0; 3] {
            return Ok(None);
        }
        solids::sweep3(
            pose,
            &relative,
            shape,
            self.cloud,
            Vector::from_array(motion),
            hit,
        )
    }
}

// Require four affinely independent converted points. Exact predicates
// only validate the dimension. Parry owns every query and returned metric.
fn spans_volume(points: &[Vector]) -> bool {
    // Validation precedes filtering, so choose a basis in input order.
    let Some((a, rest)) = points.split_first() else {
        return false;
    };
    let mut candidates = rest.iter();
    let Some(b) = candidates.find(|&v| v != a) else {
        return false;
    };
    let Some(c) = candidates.find(|&&v| {
        [(0, 1), (0, 2), (1, 2)].into_iter().any(|(i, j)| {
            let project = |p: Vector| Coord { x: p[i], y: p[j] };
            orient2d(project(*a), project(*b), project(v)) != 0.0
        })
    }) else {
        return false;
    };
    let xyz = |p: &Vector| Coord3D {
        x: p.x,
        y: p.y,
        z: p.z,
    };
    // Every earlier point was on the line through a and b.
    candidates.any(|p| orient3d(xyz(a), xyz(b), xyz(c), xyz(p)) != 0.0)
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
        let mut hull = Hull::new([0.0; 3], [0.0, 0.0, 0.0, 1.0], &mut input).unwrap();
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
