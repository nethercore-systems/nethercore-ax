//! Immediate 3D hulls need only support points. Keep Parry's exact
//! ConvexPolyhedron support lookup without building its face graph.
use super::{Body, BoxRay, Budget, Hit, INVALID, Op, Query, Result, UNSUPPORTED, solids};
use parry3d::{
    bounding_volume::{Aabb, BoundingVolume, details::point_cloud_aabb_ref},
    math::{Pose, Vector},
    query::{RayCast, details, gjk::VoronoiSimplex},
    shape::{Ball, Shape, SupportMap},
    utils::point_cloud_support_point,
};
use robust::{Coord, Coord3D, orient2d, orient3d};

#[derive(Clone, Copy)]
pub(super) struct Hull<'a> {
    pose: Pose,
    points: &'a [Vector],
}

impl SupportMap for Hull<'_> {
    fn local_support_point(&self, dir: Vector) -> Vector {
        point_cloud_support_point(dir, self.points)
    }
}

impl<'a> Hull<'a> {
    pub fn new(center: [f32; 3], q: [f32; 4], points: &'a mut [Vector]) -> Result<Self> {
        let pose = solids::pose3(center, q)?;
        // Equal support projections pick the first vertex. Use the same
        // ordering for every construction order, including raw Luau iteration.
        points.sort_unstable_by(|a, b| a.to_array().partial_cmp(&b.to_array()).unwrap());
        if !spans_volume(points) {
            return Err(INVALID);
        }
        Ok(Self { pose, points })
    }

    // Only selected pairs need bounds. A ray, an overlap and a swept box
    // all test the same world-space points. Ball sweeps keep their direct cast.
    pub fn candidate(
        self,
        query: &Query,
        cached: &mut Option<Aabb>,
        budget: &mut Budget,
    ) -> Result<bool> {
        let mut bounds = || -> Result<Aabb> {
            if let Some(b) = *cached {
                return Ok(b);
            }
            budget.charge(self.points.len() as u32)?;
            let b = point_cloud_aabb_ref(&self.pose, self.points);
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
                    Body::Ball(b) => Ball::new(b.radius)
                        .compute_aabb(&Pose::from_translation(Vector::from_array(b.center))),
                    Body::Rect(..) => return Err(UNSUPPORTED),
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

    pub fn work(self, sweep: bool) -> u32 {
        // The pair charge covers fixed work. Reserve the point scans for
        // one GJK stage, or both intersection and directional cast.
        self.points.len() as u32 * if sweep { 4 } else { 2 }
    }

    pub fn ray(self, ray: &BoxRay, limit: f32) -> Result<Option<(f32, [f32; 3])>> {
        let BoxRay::D3(ray) = ray else {
            return Err(UNSUPPORTED);
        };
        Ok(
            details::local_ray_intersection_with_support_map_with_params(
                &self,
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

    pub fn hit(self, op: Op, source: Body, motion: [f32; 3], hit: Hit) -> Result<Option<Hit>> {
        let ball;
        let (pose, shape): (Pose, &dyn SupportMap) = match &source {
            Body::Box(p, b) => (*p, b),
            Body::Ball(b) => {
                ball = Ball::new(b.radius);
                (Pose::from_translation(Vector::from_array(b.center)), &ball)
            }
            _ => return Err(UNSUPPORTED),
        };
        let relative = pose.inv_mul(&self.pose);
        if details::intersection_test_support_map_support_map(&relative, shape, &self) {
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
            &self,
            Vector::from_array(motion),
            hit,
        )
    }
}

// Require four affinely independent converted points. Exact predicates
// only validate the dimension. Parry owns every query and returned metric.
fn spans_volume(points: &[Vector]) -> bool {
    let [a, rest @ .., b] = points else {
        return false;
    };
    let mut candidates = rest.iter();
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
