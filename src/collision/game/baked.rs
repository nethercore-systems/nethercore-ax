//! Scene shapes are borrowed from the validated scene, never a native memory
//! image. Parsing the fixed header and finding a triangle are constant time.
use super::{
    Kind,
    balls::Ball,
    component, hull,
    solids::{self, Body, BoxBounds},
};
use parry3d::{
    bounding_volume::{Aabb, BoundingVolume},
    math::{Pose, Vector},
    shape::{Shape as _, Triangle},
};

type Read<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Read<&'a [u8]> {
        let (data, tail) = self.0.split_at_checked(n).ok_or("truncated scene shape")?;
        self.0 = tail;
        Ok(data)
    }

    fn word(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn id(&mut self) -> Read<u32> {
        let id = self.word()?;
        (id != 0)
            .then_some(id)
            .ok_or("expected a positive shape or part ID")
    }

    fn kind(&mut self) -> Read<Kind> {
        let tag = self.take(1)?[0];
        Kind::ALL
            .into_iter()
            .find(|k| *k as u8 == tag)
            .ok_or("unknown scene shape kind")
    }

    fn float(&mut self) -> Read<f32> {
        let n = f32::from_bits(self.word()?);
        if valid(n) {
            Ok(n)
        } else {
            Err("invalid scene shape coordinate")
        }
    }

    fn triple(&mut self) -> Read<[f32; 3]> {
        Ok([self.float()?, self.float()?, self.float()?])
    }

    fn rotation(&mut self) -> Read<[f32; 4]> {
        Ok([self.float()?, self.float()?, self.float()?, self.float()?])
    }

    fn points(&mut self) -> Read<Points<'a>> {
        let n = self.word()? as usize;
        Ok(Points(self.take(
            n.checked_mul(12).ok_or("shape vertex list too large")?,
        )?))
    }

    fn radius(&mut self) -> Read<f32> {
        let r = self.float()?;
        (r > 0.)
            .then_some(r)
            .ok_or("expected a positive shape radius")
    }

    fn leaf(&mut self, kind: Kind) -> Read<Geometry<'a>> {
        let center = self.triple()?;
        let body = match kind {
            Kind::Ball => Body::Ball(Ball {
                center,
                radius: self.radius()?,
            }),
            Kind::Box => {
                let half = self.triple()?;
                if half.iter().any(|h| *h <= 0.) {
                    return Err("expected positive box half extents");
                }
                Body::cuboid(center, half, self.rotation()?).map_err(|_| "invalid box rotation")?
            }
            Kind::Capsule => {
                let axis = self.triple()?;
                if axis == [0.; 3] {
                    return Err("expected a nonzero capsule half axis");
                }
                Body::capsule(3, center, axis, self.radius()?)
            }
            Kind::Hull => {
                let pose =
                    solids::pose3(center, self.rotation()?).map_err(|_| "invalid hull rotation")?;
                return Ok(Geometry::Hull(pose, self.points()?));
            }
            _ => return Err("a compound child must be a primitive or hull"),
        };
        Ok(Geometry::Body(body))
    }
}

fn valid(n: f32) -> bool {
    component(n.into()).is_ok_and(|v| n.to_bits() == v.to_bits())
}

// Points are little-endian triples with no alignment requirement.
#[derive(Clone, Copy)]
pub(super) struct Points<'a>(&'a [u8]);

impl Points<'_> {
    pub fn iter(self) -> impl ExactSizeIterator<Item = Vector> {
        self.0.chunks_exact(12).map(|b| {
            Vector::from_array(std::array::from_fn(|i| {
                f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
            }))
        })
    }

    fn check(self, sorted: bool) -> Read<()> {
        let mut previous = None;
        for p in self.iter() {
            if !p.to_array().into_iter().all(valid) {
                return Err("invalid shape vertex");
            }
            if sorted && previous.is_some_and(|q| p.to_array() <= q) {
                return Err("expected sorted unique hull points");
            }
            previous = Some(p.to_array());
        }
        Ok(())
    }

    fn at(self, index: u32) -> Read<Vector> {
        let i = index
            .checked_sub(1)
            .ok_or("triangle indices start at one")?;
        self.iter()
            .nth(i as usize)
            .ok_or("triangle index outside the vertex list")
    }
}

pub(super) enum Geometry<'a> {
    Body(Body),
    Hull(Pose, Points<'a>),
}

impl Geometry<'_> {
    fn validate(self) -> Read<Aabb> {
        match self {
            Self::Hull(pose, points) => {
                points.check(true)?;
                if !hull::spans_space(points.iter(), false) {
                    return Err("a hull needs four noncoplanar points");
                }
                Ok(parry3d::bounding_volume::details::point_cloud_aabb(
                    &pose,
                    points.iter(),
                ))
            }
            Self::Body(Body::Ball(b)) => Ok(parry3d::shape::Ball::new(b.radius)
                .compute_aabb(&Pose::from_translation(Vector::from_array(b.center)))),
            Self::Body(b) => {
                if let Body::Triangle3(t) = b
                    && !hull::noncollinear(t.a, t.b, t.c)
                {
                    return Err("degenerate scene triangle");
                }
                let Some(BoxBounds::D3(bounds)) = b.box_bounds(None) else {
                    return Err("expected a spatial shape");
                };
                Ok(bounds)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Shape<'a> {
    pub id: u32,
    pub category: u32,
    pub kind: Kind,
    pub count: u32,
    pub bytes: &'a [u8],
    vertices: Points<'a>,
    data: Cursor<'a>,
}

impl<'a> Shape<'a> {
    pub fn read(bytes: &'a [u8]) -> Read<Self> {
        let mut r = Cursor(bytes);
        let id = r.id()?;
        let category = r.word()?;
        let kind = r.kind()?;
        let vertices = if kind == Kind::Mesh {
            r.points()?
        } else {
            Points(&[])
        };
        let count = match kind {
            Kind::Mesh | Kind::Compound => r.word()?,
            _ => 1,
        };
        if count == 0 {
            return Err("a compound or mesh needs at least one part");
        }
        Ok(Self {
            id,
            category,
            kind,
            count,
            bytes,
            vertices,
            data: r,
        })
    }

    // A validated shape can be walked directly on every query. No sorting,
    // registry of bodies, vertex expansion or guest traversal.
    pub(super) fn next(&mut self) -> Read<(u32, u32, Geometry<'a>)> {
        let r = &mut self.data;
        match self.kind {
            Kind::Compound => {
                let part = r.id()?;
                let mask = self.category & r.word()?;
                let kind = r.kind()?;
                Ok((part, mask, r.leaf(kind)?))
            }
            Kind::Mesh => {
                let part = r.id()?;
                let mut vertex = || self.vertices.at(r.word()?);
                let face = Triangle::new(vertex()?, vertex()?, vertex()?);
                Ok((part, self.category, Geometry::Body(Body::Triangle3(face))))
            }
            kind => Ok((0, self.category, r.leaf(kind)?)),
        }
    }

    // Derive bounds from the actual collision data. No serialized bounds or
    // traversal order can disagree with this version of the geometry.
    pub fn bounds(mut self) -> Read<Aabb> {
        self.vertices.check(false)?;
        let mut bounds = Aabb::new_invalid();
        let mut previous = None;
        for _ in 0..self.count {
            let (part, _, geometry) = self.next()?;
            if previous.is_some_and(|p| p >= part) {
                return Err("expected sorted unique child or face IDs");
            }
            previous = Some(part);
            bounds.merge(&geometry.validate()?);
        }
        if !self.data.0.is_empty() {
            return Err("trailing shape data");
        }
        Ok(bounds)
    }
}
