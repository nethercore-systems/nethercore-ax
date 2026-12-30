//! Stream primitives, compound children and indexed triangles through the
//! same filtered scan. No guest data survives the call.
use super::{
    Ball, Body, Budget, Hull, INVALID, Kind, Op, Query, Result, Scan, State, Target, UNSUPPORTED,
    Vector, WORK,
    baked::{Geometry, Shape},
    component, entries, ffi,
    hull::{Cloud, Placement},
    number, posed, quaternion, radius, recycle, sequence,
    solids::{self, Scratch},
    tag, uint, unsigned, vector,
};

#[derive(Clone, Copy)]
struct Identity {
    id: u32,
    part: u32,
    category: u32,
}

struct Record {
    key: Identity,
    fields: usize,
    kind: Kind,
}

// Scene targets are keyed by identity in the private Game registry. An
// ordinary table (including a copy of the public fields) gets no such entry.
unsafe fn asset(l: State, data: &[u8]) -> Result<Option<Shape<'_>>> {
    unsafe {
        if ffi::lua_type(l, -1) != ffi::LUA_TTABLE {
            return Ok(None);
        }
        ffi::lua_pushvalue(l, -1);
        ffi::lua_rawget(l, ffi::LUA_REGISTRYINDEX);
        let at =
            (ffi::lua_type(l, -1) == ffi::LUA_TNUMBER).then(|| ffi::lua_tointeger(l, -1) as usize);
        ffi::lua_pop(l, 1);
        let Some(at) = at else { return Ok(None) };
        let (size, tail) = data
            .get(at..)
            .and_then(|s| s.split_first_chunk::<4>())
            .ok_or(INVALID)?;
        let bytes = tail
            .get(..u32::from_le_bytes(*size) as usize)
            .ok_or(INVALID)?;
        Shape::read(bytes).map(Some).map_err(|_| INVALID)
    }
}

unsafe fn record(l: State, budget: &mut Budget, requests: usize) -> Result<Record> {
    unsafe {
        // Read the filter fields while validating the dense record, in
        // whatever order Luau visits its array and hash parts.
        let mut filter = [0; 2];
        let fields = entries(l, 6, INVALID, |key| {
            if matches!(key, 1 | 2) {
                if ffi::lua_type(l, -1) != ffi::LUA_TNUMBER {
                    return Err(INVALID);
                }
                filter[key - 1] = unsigned(ffi::lua_tonumber(l, -1))?;
            }
            Ok(())
        })?;
        let [id, category] = filter;
        if fields < 5 || id == 0 {
            return Err(INVALID);
        }
        // Include each row's filter and simple slab test.
        let decode = if fields == 6 { 16 } else { 10 };
        budget.charge(decode + requests.div_ceil(2) as u32)?;
        Ok(Record {
            key: Identity {
                id,
                part: 0,
                category,
            },
            fields,
            kind: tag(l, 1, Kind::read)?,
        })
    }
}

// Bound the dense key scan by remaining decode work before allocating,
// without relying on Luau's sparse array border.
unsafe fn list(l: State, budget: &mut Budget) -> Result<usize> {
    let max = budget.meter.remaining() / 8;
    let count = unsafe { sequence(l, max as usize, WORK) };
    if count == Err(WORK) {
        budget.charge(8 * (max + 1))?;
    }
    let n = count?;
    if n == 0 {
        return Err(INVALID);
    }
    budget.charge(8 * n as u32)?;
    Ok(n)
}

unsafe fn points(
    l: State,
    dim: usize,
    slot: ffi::lua_Integer,
    cloud: &mut Cloud,
    budget: &mut Budget,
) -> Result<()> {
    unsafe {
        ffi::lua_rawgeti(l, -1, slot);
        let n = list(l, budget)?;
        budget.scratch(n * size_of::<Vector>())?;
        cloud.points.clear();
        cloud.points.reserve_exact(n);
        for i in 1..=n {
            cloud.points.push(Vector::from_array(vector(l, i, dim)?));
        }
        ffi::lua_pop(l, 1);
    }
    Ok(())
}

unsafe fn placement(l: State, dim: usize, p: [f32; 3], fields: usize) -> Result<Placement> {
    unsafe {
        Ok(if dim == 2 {
            let angle = if fields == 6 {
                component(number(l, 6)?)?
            } else {
                0.0
            };
            Placement::D2(solids::pose2(p, angle))
        } else {
            let q = if fields == 6 {
                quaternion(l, 6)?
            } else {
                [0.0, 0.0, 0.0, 1.0]
            };
            Placement::D3(solids::pose3(p, q)?)
        })
    }
}

impl Placement {
    // Resolve rigid children once for the entire group. Keep capsule axes
    // centred during rotation just as for a standalone capsule.
    fn body(self, child: Body) -> Result<Body> {
        use Body::*;
        use Placement::*;
        use parry2d::math::Pose as Pose2;
        use parry3d::math::Pose as Pose3;
        Ok(match (self, child) {
            (pose, Ball(mut b)) => {
                let c = Vector::from_array(b.center);
                b.center = match pose {
                    D2(p) => (p * c.truncate()).extend(0.0),
                    D3(p) => p * c,
                }
                .to_array();
                Ball(b)
            }
            (D2(p), Rect(q, b)) => Rect(p * q, b),
            (D3(p), Box(q, b)) => Box(p * q, b),
            (D2(p), Capsule2(c, b)) => {
                Capsule2(p * c, b.transform_by(&Pose2::from_rotation(p.rotation)))
            }
            (D3(p), Capsule3(c, b)) => {
                Capsule3(p * c, b.transform_by(&Pose3::from_rotation(p.rotation)))
            }
            _ => return Err(UNSUPPORTED),
        })
    }
}

struct Batch<'a, const K: usize> {
    rows: &'a mut [Scan<K>],
    excluded: &'a [u32],
    dim: usize,
    has_ray: bool,
    volumes: bool,
    sweeps: bool,
}

impl<const K: usize> Batch<'_, K> {
    fn baked(&mut self, mut shape: Shape, cloud: &mut Cloud, scratch: &mut Scratch) -> Result<()> {
        if self.dim != 3 {
            return Err(UNSUPPORTED);
        }
        // Prepay the entire immutable slice and the filter pass before
        // looking up a vertex. Narrow phase and hit handling stay shared.
        let filters = 2 + self.rows.len().div_ceil(2) as u32;
        scratch
            .budget
            .charge(6 + shape.bytes.len().div_ceil(4) as u32 + shape.count * filters)?;
        for _ in 0..shape.count {
            let (part, category, geometry) = shape.next().map_err(|_| INVALID)?;
            let target = match geometry {
                Geometry::Body(b) => Target::Body(b),
                Geometry::Hull(pose, points) => {
                    Target::Hull(Hull::baked(pose, cloud, points, scratch.budget)?)
                }
            };
            self.visit(
                Identity {
                    id: shape.id,
                    part,
                    category,
                },
                !matches!(shape.kind, Kind::Ball | Kind::Mesh),
                target,
                scratch,
            )?;
        }
        Ok(())
    }

    unsafe fn primitive(
        &self,
        l: State,
        kind: Kind,
        p: [f32; 3],
        fields: usize,
    ) -> Result<Target<'static>> {
        unsafe {
            if let Kind::Ball = kind {
                if fields != 5 {
                    return Err(INVALID);
                }
                return Ok(Target::Body(Body::Ball(Ball {
                    center: p,
                    radius: radius(l, 5)?,
                })));
            }
            if fields == 6 {
                return Ok(Target::Body(posed(l, kind, p, 5, self.dim)?));
            }
            if let Kind::Capsule = kind {
                return Err(INVALID);
            }
            // Preserve the unsupported radius-shaped target with a box tag.
            if !self.has_ray {
                let kind = ffi::lua_rawgeti(l, -1, 5);
                ffi::lua_pop(l, 1);
                if kind == ffi::LUA_TNUMBER {
                    return Err(UNSUPPORTED);
                }
            }
            let hi = vector(l, 5, self.dim)?;
            if (0..self.dim).any(|k| p[k] >= hi[k]) {
                return Err(INVALID);
            }
            Ok(Target::Bounds(p, hi))
        }
    }

    unsafe fn leaf(
        &mut self,
        l: State,
        row: Record,
        parent: Option<Placement>,
        cloud: &mut Cloud,
        scratch: &mut Scratch,
    ) -> Result<()> {
        let Record { key, fields, kind } = row;
        unsafe {
            let p = vector(l, 4, self.dim)?;
            let target = if let Kind::Hull = kind {
                let local = placement(l, self.dim, p, fields)?;
                let pose = match (parent, local) {
                    (None, q) => q,
                    (Some(Placement::D2(p)), Placement::D2(q)) => Placement::D2(p * q),
                    (Some(Placement::D3(p)), Placement::D3(q)) => Placement::D3(p * q),
                    _ => return Err(UNSUPPORTED),
                };
                points(l, self.dim, 5, cloud, scratch.budget)?;
                Target::Hull(Hull::new(pose, cloud)?)
            } else {
                let shape = self.primitive(l, kind, p, fields)?;
                match (parent, shape) {
                    (None, s) => s,
                    (Some(p), Target::Body(b)) => Target::Body(p.body(b)?),
                    (Some(p), Target::Bounds(lo, hi)) => {
                        Target::Body(p.body(Body::bounds(self.dim, lo, hi)?)?)
                    }
                    _ => return Err(UNSUPPORTED),
                }
            };
            self.visit(key, fields == 6 || parent.is_some(), target, scratch)
        }
    }

    fn visit(
        &mut self,
        key: Identity,
        posed: bool,
        mut target: Target,
        scratch: &mut Scratch,
    ) -> Result<()> {
        // Convert min/max once for all sweeps, even if every sweep masks
        // this box. Reconstructing the endpoints would change ray hits.
        let converted = match target {
            Target::Bounds(lo, hi) if self.volumes => {
                Some(Target::Body(Body::bounds(self.dim, lo, hi)?))
            }
            _ => None,
        };
        let mut hull_bounds = None;
        let bounds = match converted.as_ref().unwrap_or(&target) {
            Target::Body(body) if self.sweeps => body.box_bounds(None),
            _ => None,
        };
        let ray_cost = match target {
            Target::Bounds(..) => 0,
            _ if posed => 4,
            _ => 2,
        };
        for row in &mut *self.rows {
            if key.category & row.req.mask != 0
                && !self.excluded[row.excluded.clone()].contains(&key.id)
            {
                if let Target::Hull(hull) = &target
                    && !hull.candidate(&row.req.query, &mut hull_bounds, scratch.budget)?
                {
                    continue;
                }
                let cast = match row.req.query {
                    Query::Ray { .. } => ray_cost,
                    Query::Volume { path, .. } => {
                        if let (Some(path), Some(bounds)) = (path, bounds)
                            && !path.intersects(bounds)
                        {
                            continue;
                        }
                        row.req.volume_work()
                    }
                };
                if cast != 0 {
                    scratch.budget.charge(cast)?;
                }
                if let Target::Hull(hull) = &mut target {
                    let two_tests = matches!(
                        row.req.query,
                        Query::Volume {
                            op: Op::Sweep | Op::Closest | Op::Distance,
                            ..
                        }
                    );
                    hull.prepare(two_tests, scratch.budget)?;
                }
                let shape = match row.req.query {
                    Query::Volume { .. } => converted.as_ref().unwrap_or(&target),
                    Query::Ray { .. } => &target,
                };
                row.test(key.id, key.part, shape, scratch)?;
            }
        }
        Ok(())
    }

    unsafe fn parts(
        &mut self,
        l: State,
        owner: Record,
        cloud: &mut Cloud,
        scratch: &mut Scratch,
    ) -> Result<()> {
        unsafe {
            let (parent, vertex_bytes) = if let Kind::Compound = owner.kind {
                let origin = vector(l, 4, self.dim)?;
                (Some(placement(l, self.dim, origin, owner.fields)?), 0)
            } else {
                if owner.fields != 5 {
                    return Err(INVALID);
                }
                points(l, self.dim, 4, cloud, scratch.budget)?;
                (None, cloud.points.len() * size_of::<Vector>())
            };
            ffi::lua_rawgeti(l, -1, 5);
            let n = list(l, scratch.budget)?;
            // Retain just the IDs while streaming each part. Account for the
            // ID sort and any simultaneous mesh vertices or child hull.
            let bytes = n * size_of::<u32>();
            scratch
                .budget
                .charge(n as u32 * n.next_power_of_two().ilog2())?;
            scratch.budget.scratch(bytes + vertex_bytes)?;
            scratch.budget.workspace += bytes;
            let slot = &scratch.budget.meter.queries.parts;
            let mut ids = slot.take();
            ids.reserve_exact(n);
            for i in 1..=n {
                ffi::lua_rawgeti(l, -1, i as _);
                if let Some(p) = parent {
                    let mut child = record(l, scratch.budget, self.rows.len())?;
                    if matches!(child.kind, Kind::Mesh | Kind::Compound) {
                        return Err(UNSUPPORTED);
                    }
                    ids.push(child.key.id);
                    child.key = Identity {
                        id: owner.key.id,
                        part: child.key.id,
                        category: owner.key.category & child.key.category,
                    };
                    self.leaf(l, child, Some(p), cloud, scratch)?;
                } else {
                    scratch
                        .budget
                        .charge(10 + self.rows.len().div_ceil(2) as u32)?;
                    let (part, face) = face(l, &cloud.points, self.dim)?;
                    ids.push(part);
                    self.visit(
                        Identity { part, ..owner.key },
                        false,
                        Target::Body(face),
                        scratch,
                    )?;
                }
                ffi::lua_pop(l, 1);
            }
            ffi::lua_pop(l, 1);
            ids.sort_unstable();
            if ids.windows(2).any(|w| w[0] == w[1]) {
                return Err(INVALID);
            }
            recycle(slot, ids);
            scratch.budget.workspace -= bytes;
            Ok(())
        }
    }
}

unsafe fn face(l: State, points: &[Vector], dim: usize) -> Result<(u32, Body)> {
    unsafe {
        if sequence(l, 4, INVALID)? != 4 {
            return Err(INVALID);
        }
        let part = uint(l, 1)?;
        if part == 0 {
            return Err(INVALID);
        }
        let vertex = |i: usize| {
            let j = uint(l, i)?.checked_sub(1).ok_or(INVALID)?;
            points.get(j as usize).copied().ok_or(INVALID)
        };
        Ok((
            part,
            Body::triangle(dim, [vertex(2)?, vertex(3)?, vertex(4)?])?,
        ))
    }
}

// Validate every target once, even after a zero-distance hit or when no
// request selected it. A group can mix rays with box and capsule sweeps.
pub(super) unsafe fn scan<const N: usize, const K: usize>(
    l: State,
    n: usize,
    rows: &mut [Scan<K>],
    excluded: &[u32],
    budget: &mut Budget,
) -> Result<()> {
    let mut ids = [0; N];
    let buffers = &budget.meter.queries;
    let mut cloud = Cloud::new(buffers.points.take());
    let mut scratch = Scratch::new(budget);
    let dim = rows[0].req.dim;
    let has_ray = rows
        .iter()
        .any(|row| matches!(row.req.query, Query::Ray { .. }));
    let volumes = rows
        .iter()
        .any(|row| matches!(row.req.query, Query::Volume { .. }));
    let sweeps = rows
        .iter()
        .any(|row| matches!(row.req.query, Query::Volume { path: Some(_), .. }));
    let mut batch = Batch {
        dim,
        rows,
        excluded,
        has_ray,
        volumes,
        sweeps,
    };
    unsafe {
        for i in 0..n {
            ffi::lua_rawgeti(l, -1, (i + 1) as _);
            let mut claim = |id| {
                if ids[..i].contains(&id) {
                    return Err(INVALID);
                }
                ids[i] = id;
                Ok(())
            };
            if let Some(scene) = &buffers.scene
                && let Some(shape) = asset(l, scene.data())?
            {
                claim(shape.id)?;
                batch.baked(shape, &mut cloud, &mut scratch)?;
            } else {
                let row = record(l, scratch.budget, batch.rows.len())?;
                claim(row.key.id)?;
                match row.kind {
                    Kind::Mesh | Kind::Compound => batch.parts(l, row, &mut cloud, &mut scratch)?,
                    _ => batch.leaf(l, row, None, &mut cloud, &mut scratch)?,
                }
            }
            ffi::lua_pop(l, 1);
        }
    }
    recycle(&buffers.points, cloud.points);
    recycle(&buffers.contacts, scratch.manifold.points);
    Ok(())
}

#[test]
fn mesh_sweep_matches_an_exhaustive_scan() {
    use super::{Meter, Request};
    for dim in [2, 3] {
        let motion = [6.0, 0.0, 0.0];
        let run = |accelerated| {
            let meter = Meter::budget(25_000);
            let mut budget = Budget::new(&meter);
            let mut scratch = Scratch::new(&mut budget);
            let source = Body::capsule(dim, [0.0; 3], [0.0, 0.5, 0.0], 0.5);
            let path = if accelerated {
                source.box_bounds(Some(motion))
            } else {
                None
            };
            let req = Request {
                query: Query::Volume {
                    op: Op::Sweep,
                    source,
                    motion,
                    path,
                },
                dim,
                mask: 1,
                cap: 1,
            };
            let mut row = Scan::<1>::new(req, 0..0);
            let mut batch = Batch {
                rows: std::slice::from_mut(&mut row),
                excluded: &[],
                dim,
                volumes: true,
                sweeps: accelerated,
                has_ray: false,
            };
            for part in 1..=96 {
                let y = (part as f32 - 35.0) * 8.0;
                let v = |x, y, z| Vector::new(x, y, if dim == 2 { 0.0 } else { z });
                let c = if dim == 2 {
                    v(5.0, y, 0.0)
                } else {
                    v(3.0, y, 2.0)
                };
                let tri =
                    Body::triangle(dim, [v(3.0, y - 2.0, -2.0), v(3.0, y + 2.0, -2.0), c]).unwrap();
                let shape = Target::Body(tri);
                // No path bounds means every face reaches the same narrow phase
                // and pays its normal pair charge.
                batch
                    .visit(
                        Identity {
                            id: 1,
                            part,
                            category: 1,
                        },
                        false,
                        shape,
                        &mut scratch,
                    )
                    .unwrap();
            }
            assert_eq!(row.count, 1);
            let h = row.hits[0];
            assert_eq!(h.part, 35);
            ((h.metric, h.geometry), budget.cost)
        };
        let (hit, fast) = run(true);
        let (reference, full) = run(false);
        assert_eq!(hit, reference);
        assert!(fast < full);
    }
}
