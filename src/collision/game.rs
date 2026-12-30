//! Raw access inside the protected Game call, not mlua handles
//! that would outlive a restored arena. No callbacks or retained collision state.
mod balls;
mod hull;
mod solids;
use super::{flush_tiny, parry_boxes::BoxRay};
use crate::host::Meter;
use balls::Ball;
use hull::Hull;
use mlua::ffi;
use parry3d::math::Vector;
use solids::Body;
use std::{cell::Cell, ffi::CStr};

type State = *mut ffi::lua_State;
type Result<T> = std::result::Result<T, &'static CStr>;
const INVALID: &CStr = c"invalid";
const UNSUPPORTED: &CStr = c"unsupported";
// Internal only. Unwind the native scan and drop the contact buffer before
// raising the terminal Luau error at the binding boundary.
const WORK: &CStr = c"work_budget";
// Deterministic upper bounds for the fixed native scan records.
const ROW: usize = 192;
const HIT: usize = 48;
const SMALL: usize = 16;
const ARENA: usize = 64;

// Keep only empty capacity on the VM's meter, outside checkpoints. A failed
// scan can discard any buffer. Its next reservation and work are unchanged.
#[derive(Default)]
pub(crate) struct Buffers {
    points: Cell<Vec<Vector>>,
    excluded: Cell<Vec<u32>>,
    contacts: Cell<Vec<parry3d::query::TrackedContact<()>>>,
}

fn recycle<T>(slot: &Cell<Vec<T>>, mut used: Vec<T>) {
    used.clear();
    slot.set(used);
}

#[derive(Clone, Copy, Default)]
enum Geometry {
    #[default]
    None,
    Normal([f32; 3]),
    Contact([[f32; 3]; 3]),
}

#[derive(Clone, Copy, Default)]
struct Hit {
    metric: f32,
    id: u32,
    geometry: Geometry,
}

impl Hit {
    fn contact<const D: usize>(&mut self, vectors: [[f32; D]; 3]) {
        let vectors = vectors.map(|v| v.map(flush_tiny));
        if vectors[0] != [0.0; D] {
            self.geometry = Geometry::Contact(vectors.map(|v| {
                let mut xyz = [0.0; 3];
                xyz[..D].copy_from_slice(&v);
                xyz
            }));
        }
    }

    fn vectors(&self) -> &[[f32; 3]] {
        match &self.geometry {
            Geometry::None => &[],
            Geometry::Normal(n) => std::slice::from_ref(n),
            Geometry::Contact(v) => v,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Overlap,
    Contact,
    Sweep,
    Distance,
    Closest,
}

impl Op {
    fn separation(self) -> bool {
        matches!(self, Self::Closest | Self::Distance)
    }
}

#[derive(Clone, Copy)]
enum Query {
    Ray {
        ray: BoxRay,
        limit: f32,
        normal: bool,
    },
    Volume {
        op: Op,
        source: Body,
        motion: [f32; 3],
        path: Option<solids::BoxBounds>,
    },
}

enum Target<'a> {
    Bounds([f32; 3], [f32; 3]),
    Body(Body),
    Hull(Hull<'a>),
}

enum Kind {
    Box,
    Ball,
    Capsule,
    Hull,
}

impl Kind {
    fn read(name: &[u8]) -> Option<Self> {
        match name {
            b"box" => Some(Self::Box),
            b"ball" => Some(Self::Ball),
            b"capsule" => Some(Self::Capsule),
            b"hull" => Some(Self::Hull),
            _ => None,
        }
    }
}

impl<'a> Target<'a> {
    // Validate the whole record, even for a masked or excluded target.
    unsafe fn read(
        l: State,
        dim: usize,
        has_ray: bool,
        fields: usize,
        cloud: &'a mut hull::Cloud,
        budget: &mut Budget,
    ) -> Result<Self> {
        unsafe {
            let kind = tag(l, 1, Kind::read)?;
            let p = vector(l, 4, dim)?;
            if let Kind::Hull = kind {
                let pose = if dim == 2 {
                    let angle = if fields == 6 {
                        component(number(l, 6)?)?
                    } else {
                        0.0
                    };
                    hull::Placement::D2(solids::pose2(p, angle))
                } else {
                    let q = if fields == 6 {
                        quaternion(l, 6)?
                    } else {
                        [0.0, 0.0, 0.0, 1.0]
                    };
                    hull::Placement::D3(solids::pose3(p, q)?)
                };
                ffi::lua_rawgeti(l, -1, 5);
                // Bound the dense length scan by remaining decode work before
                // allocating, without relying on Luau's sparse array border.
                let max = budget.meter.remaining() / 8;
                let count = sequence(l, max as usize, WORK);
                if count == Err(WORK) {
                    budget.charge(8 * (max + 1))?;
                }
                let n = count?;
                if n <= dim {
                    return Err(INVALID);
                }
                // Every scan reuses one vector, including single requests.
                budget.scratch(n * size_of::<Vector>())?;
                budget.charge(8 * n as u32)?;
                let points = &mut cloud.points;
                points.clear();
                points.reserve_exact(n);
                for i in 1..=n {
                    points.push(Vector::from_array(vector(l, i, dim)?));
                }
                ffi::lua_pop(l, 1);
                return Ok(Target::Hull(Hull::new(pose, cloud)?));
            }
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
                return Ok(Target::Body(posed(l, kind, p, 5, dim)?));
            }
            if let Kind::Capsule = kind {
                return Err(INVALID);
            }
            // Preserve the unsupported radius-shaped target with a box tag.
            if !has_ray {
                let kind = ffi::lua_rawgeti(l, -1, 5);
                ffi::lua_pop(l, 1);
                if kind == ffi::LUA_TNUMBER {
                    return Err(UNSUPPORTED);
                }
            }
            let hi = vector(l, 5, dim)?;
            if (0..dim).any(|k| p[k] >= hi[k]) {
                return Err(INVALID);
            }
            Ok(Target::Bounds(p, hi))
        }
    }
}

impl Query {
    fn limit(&self) -> usize {
        match self {
            Self::Volume {
                source: Body::Ball(_),
                ..
            } => SMALL,
            _ => ARENA,
        }
    }

    fn hit(
        &self,
        dim: usize,
        target: &Target,
        id: u32,
        scratch: &mut solids::Scratch,
    ) -> Result<Option<Hit>> {
        let mut hit = Hit {
            id,
            ..Hit::default()
        };
        match self {
            Self::Ray { ray, limit, normal } => {
                let entry = match target {
                    Target::Bounds(lo, hi) => ray.cast(*lo, *hi, *limit, *normal),
                    Target::Body(shape) => shape.ray(ray, *limit, *normal)?,
                    Target::Hull(shape) => shape.ray(ray, *limit)?,
                };
                let Some((distance, face)) = entry else {
                    return Ok(None);
                };
                if !(0.0..=*limit).contains(&distance) {
                    return Err(INVALID);
                }
                hit.metric = distance + 0.0;
                if *normal {
                    let face = face.map(flush_tiny);
                    if face != [0.0; 3] {
                        hit.geometry = Geometry::Normal(face);
                    }
                }
                Ok(Some(hit))
            }
            Self::Volume {
                op, source, motion, ..
            } => {
                let other = match target {
                    Target::Body(body) => *body,
                    Target::Hull(hull) => return hull.hit(*op, *source, *motion, hit),
                    Target::Bounds(..) => return Err(INVALID),
                };
                if let (Body::Ball(a), Body::Ball(b)) = (*source, other)
                    && !op.separation()
                {
                    balls::hit(dim, *op, a, *motion, b, hit)
                } else {
                    solids::hit(dim, *op, *source, *motion, other, hit, scratch)
                }
            }
        }
    }
}

unsafe fn posed(l: State, kind: Kind, center: [f32; 3], start: usize, dim: usize) -> Result<Body> {
    unsafe {
        if let Kind::Capsule = kind {
            let axis = vector(l, start, dim)?;
            if axis == [0.0; 3] {
                return Err(INVALID);
            }
            return Ok(Body::capsule(dim, center, axis, radius(l, start + 1)?));
        }
        if !matches!(kind, Kind::Box) {
            return Err(UNSUPPORTED);
        }
        let half = vector(l, start, dim)?;
        if half[..dim].iter().any(|&x| x <= 0.0) {
            return Err(INVALID);
        }
        if dim == 2 {
            Ok(Body::rect(center, half, component(number(l, start + 1)?)?))
        } else {
            Body::cuboid(center, half, quaternion(l, start + 1)?)
        }
    }
}

unsafe fn source(l: State, index: Key, dim: usize, center: [f32; 3]) -> Result<Body> {
    unsafe {
        let kind = index.get(l);
        if kind == ffi::LUA_TTABLE {
            if sequence(l, 3, INVALID)? != 3 {
                return Err(INVALID);
            }
            let kind = tag(l, 1, Kind::read)?;
            let shape = posed(l, kind, center, 2, dim)?;
            ffi::lua_pop(l, 1);
            Ok(shape)
        } else {
            ffi::lua_pop(l, 1);
            Ok(Body::Ball(Ball {
                center,
                radius: radius(l, index)?,
            }))
        }
    }
}

// All helpers use the table at the top, restore the stack on success and
// abandon it on rejection. Only raw reads; never coerce strings to numbers.
unsafe fn sequence(l: State, max: usize, overflow: &'static CStr) -> Result<usize> {
    unsafe { entries(l, max, overflow, |_| Ok(())) }
}

// Visit values while checking keys. Use the actual index, never the order
// of Luau's array and hash storage. The visitor leaves the stack unchanged.
unsafe fn entries(
    l: State,
    max: usize,
    overflow: &'static CStr,
    mut visit: impl FnMut(usize) -> Result<()>,
) -> Result<usize> {
    unsafe {
        if ffi::lua_type(l, -1) != ffi::LUA_TTABLE {
            return Err(INVALID);
        }
        let mut count = 0;
        let mut highest = 0;
        let mut valid_keys = true;
        let mut cursor = 0;
        loop {
            cursor = ffi::lua_rawiter(l, -1, cursor);
            if cursor < 0 {
                break;
            }
            if count == max {
                return Err(overflow);
            }
            if ffi::lua_type(l, -2) == ffi::LUA_TNUMBER {
                let k = ffi::lua_tonumber(l, -2);
                let index = k as u32;
                valid_keys &= k == f64::from(index) && (1..=max).contains(&(index as usize));
                if valid_keys {
                    highest = highest.max(index as usize);
                    visit(index as usize - 1)?;
                }
            } else {
                valid_keys = false;
            }
            count += 1;
            ffi::lua_pop(l, 2);
        }
        // Distinct positive integer keys with max == count are exactly 1..n.
        (valid_keys && highest == count)
            .then_some(count)
            .ok_or(INVALID)
    }
}

unsafe fn tag<T>(
    l: State,
    index: ffi::lua_Integer,
    parse: impl FnOnce(&[u8]) -> Option<T>,
) -> Result<T> {
    unsafe {
        if ffi::lua_rawgeti(l, -1, index) != ffi::LUA_TSTRING {
            return Err(INVALID);
        }
        let mut len = 0;
        let p = ffi::lua_tolstring(l, -1, &mut len);
        let value = parse(std::slice::from_raw_parts(p.cast::<u8>(), len)).ok_or(UNSUPPORTED)?;
        ffi::lua_pop(l, 1);
        Ok(value)
    }
}

// Compact requests and named rows share scalar, vector and shape decoding.
// The trusted wrapper passes a group in slot 1 only after checking update
// authority and the named fields. Compact calls always have a boolean there.
#[derive(Clone, Copy, PartialEq)]
enum Format {
    Compact,
    Named,
}

#[derive(Clone, Copy)]
enum Key {
    Index(usize),
    Field(i32, &'static CStr),
}

impl From<usize> for Key {
    fn from(i: usize) -> Self {
        Self::Index(i)
    }
}

impl Key {
    unsafe fn get(self, l: State) -> i32 {
        unsafe {
            match self {
                Self::Index(i) => ffi::lua_rawgeti(l, -1, i as _),
                Self::Field(slot, name) => ffi::lua_rawgetfield(l, slot, name.as_ptr()),
            }
        }
    }
}

impl Format {
    fn key(self, i: usize, name: &'static CStr) -> Key {
        match self {
            Self::Compact => Key::Index(i),
            Self::Named => Key::Field(-1, name),
        }
    }

    fn shared(self, i: usize, name: &'static CStr) -> Key {
        match self {
            Self::Compact => Key::Index(i),
            Self::Named => Key::Field(1, name),
        }
    }
}

unsafe fn number(l: State, index: impl Into<Key>) -> Result<f64> {
    unsafe {
        if index.into().get(l) != ffi::LUA_TNUMBER {
            return Err(INVALID);
        }
        let n = ffi::lua_tonumber(l, -1);
        ffi::lua_pop(l, 1);
        Ok(n)
    }
}

unsafe fn uint(l: State, index: impl Into<Key>) -> Result<u32> {
    unsigned(unsafe { number(l, index)? })
}

fn unsigned(n: f64) -> Result<u32> {
    (n == f64::from(n as u32))
        .then_some(n as u32)
        .ok_or(INVALID)
}

fn component(n: f64) -> Result<f32> {
    let x = flush_tiny(n as f32);
    (x.abs() <= 1_048_576.0).then_some(x).ok_or(INVALID)
}

// A distance cap or a required zero must not change meaning on conversion.
fn strict_component(n: f64) -> Result<f32> {
    let x = component(n)?;
    (n == 0.0 || x != 0.0).then_some(x).ok_or(INVALID)
}

unsafe fn vector(l: State, index: impl Into<Key>, dim: usize) -> Result<[f32; 3]> {
    unsafe { components(l, index, dim, component) }
}

unsafe fn quaternion(l: State, index: usize) -> Result<[f32; 4]> {
    unsafe { components(l, index, 4, component) }
}

unsafe fn components<const N: usize>(
    l: State,
    index: impl Into<Key>,
    dim: usize,
    convert: impl Fn(f64) -> Result<f32>,
) -> Result<[f32; N]> {
    unsafe {
        index.into().get(l);
        debug_assert!(dim <= N);
        let mut v = [0.0; N];
        let count = entries(l, dim, INVALID, |i| {
            if ffi::lua_type(l, -1) != ffi::LUA_TNUMBER {
                return Err(INVALID);
            }
            v[i] = convert(ffi::lua_tonumber(l, -1))?;
            Ok(())
        })?;
        if count != dim {
            return Err(INVALID);
        }
        ffi::lua_pop(l, 1);
        Ok(v)
    }
}

unsafe fn radius(l: State, index: impl Into<Key>) -> Result<f32> {
    let r = component(unsafe { number(l, index)? })?;
    (r > 0.0).then_some(r).ok_or(INVALID)
}

#[derive(Clone, Copy)]
struct Request {
    query: Query,
    dim: usize,
    mask: u32,
    cap: usize,
}

unsafe fn request(l: State, header: &mut Budget<'_>, format: Format) -> Result<Request> {
    unsafe {
        let (op, normal) = if format == Format::Named {
            // Rays must supply a boolean (even false). Sweeps forbid the key.
            let kind = ffi::lua_rawgetfield(l, -1, c"normal".as_ptr());
            let value = ffi::lua_toboolean(l, -1) != 0;
            ffi::lua_pop(l, 1);
            match kind {
                ffi::LUA_TNIL => (Some(Op::Sweep), false),
                ffi::LUA_TBOOLEAN => (None, value),
                _ => return header.field("normal", Err(INVALID)),
            }
        } else {
            let fields = header.field("request", sequence(l, 10, INVALID))?;
            if fields < 9 {
                return header.field("request", Err(INVALID));
            }
            let op = header.field(
                "operation",
                tag(l, 1, |name| match name {
                    b"ray" => Some(None),
                    b"overlap" => Some(Some(Op::Overlap)),
                    b"contact" => Some(Some(Op::Contact)),
                    b"distance" => Some(Some(Op::Distance)),
                    b"closest" => Some(Some(Op::Closest)),
                    b"sweep" => Some(Some(Op::Sweep)),
                    _ => None,
                }),
            )?;
            (op, fields == 10)
        };
        if !cfg!(all(
            target_arch = "x86_64",
            any(
                all(target_os = "windows", target_env = "msvc"),
                all(target_os = "linux", target_env = "gnu")
            ),
            not(any(target_feature = "avx", target_feature = "fma"))
        )) {
            return Err(UNSUPPORTED);
        }
        let dim = header.field("dimension", uint(l, format.shared(2, c"dimension")))? as usize;
        if !matches!(dim, 2 | 3) {
            return header.field("dimension", Err(UNSUPPORTED));
        }
        let origin = header.field("origin", vector(l, format.key(3, c"origin"), dim))?;
        let mask = header.field("mask", uint(l, format.key(7, c"mask")))?;
        let cap = header.field("limit", uint(l, format.key(9, c"limit")))? as usize;
        let query = if let Some(op) = op {
            if normal {
                return header.field("normal", Err(INVALID));
            }
            let convert = if op == Op::Sweep {
                component
            } else {
                strict_component
            };
            let motion = header.field(
                "motion",
                components(l, format.key(5, c"motion"), dim, convert),
            )?;
            if op != Op::Sweep && motion != [0.0; 3] {
                return header.field("motion", Err(INVALID));
            }
            let source = header.field("body", source(l, format.key(4, c"body"), dim, origin))?;
            Query::Volume {
                op,
                source,
                motion,
                path: if op == Op::Sweep {
                    source.box_bounds(Some(motion))
                } else {
                    None
                },
            }
        } else {
            if normal && format == Format::Compact {
                header.field(
                    "normal",
                    tag(l, 10, |name| (name == b"normal").then_some(())),
                )?;
            }
            let direction =
                header.field("direction", vector(l, format.key(4, c"direction"), dim))?;
            let limit = header.field(
                "distance",
                number(l, format.key(5, c"distance")).and_then(strict_component),
            )?;
            if limit < 0.0 {
                return header.field("distance", Err(INVALID));
            }
            let ray = header.field(
                "direction",
                BoxRay::new(dim, origin, direction).ok_or(INVALID),
            )?;
            Query::Ray { ray, limit, normal }
        };
        if cap > query.limit() {
            return header.field("limit", Err(c"hit_limit"));
        }
        Ok(Request {
            query,
            dim,
            mask,
            cap,
        })
    }
}

// Leave the exclusion list on top. Check its length before reserving scratch.
unsafe fn exclusions(l: State, max: usize, format: Format) -> Result<usize> {
    unsafe {
        format.key(8, c"exclude").get(l);
        sequence(l, max, c"exclusion_limit")
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Refusal {
    Scratch(usize),
    Field(usize, &'static str),
}

// Count through the first refused charge so diagnostics include headers,
// filters and any initial contacts, even on a failed tick.
struct Budget<'a> {
    meter: &'a Meter,
    requests: usize,
    targets: Option<usize>,
    cost: u32,
    refused: Option<Refusal>,
    group_row: Option<usize>,
    workspace: usize,
}

impl<'a> Budget<'a> {
    fn new(meter: &'a Meter) -> Self {
        Self {
            meter,
            requests: 1,
            targets: None,
            cost: 0,
            refused: None,
            group_row: None,
            workspace: 0,
        }
    }

    // Keep only the failing field. The compact single-call API has no row.
    fn field<T>(&mut self, name: &'static str, value: Result<T>) -> Result<T> {
        value.inspect_err(|_| {
            self.refused = self.group_row.map(|row| Refusal::Field(row, name));
        })
    }

    fn charge(&mut self, units: u32) -> Result<()> {
        self.cost += units;
        self.meter.charge(units).map_err(|_| WORK)
    }

    fn reserve(
        &mut self,
        n: usize,
        workspace: usize,
        volumes: usize,
        exclusions: usize,
    ) -> Result<()> {
        self.targets = Some(n);
        self.workspace = workspace;
        self.scratch(0)?;
        self.charge((16 * volumes + 2 * exclusions) as u32)
    }

    fn scratch(&mut self, points: usize) -> Result<()> {
        self.meter
            .reserve_query(self.workspace + points)
            .map_err(|bytes| {
                self.refused = Some(Refusal::Scratch(bytes));
                c"budget"
            })
    }
}

unsafe fn cast(l: State, budget: &mut Budget) -> Result<()> {
    unsafe {
        budget.charge(128)?;
        if ffi::lua_gettop(l) != 2
            || ffi::lua_toboolean(l, 1) == 0
            || ffi::lua_type(l, 2) != ffi::LUA_TTABLE
        {
            return Err(INVALID);
        }
        let format = if ffi::lua_type(l, 1) == ffi::LUA_TTABLE {
            Format::Named
        } else {
            Format::Compact
        };
        // Both forms of a group have a table at index one. The compact
        // single-request form starts with an operation name.
        let grouped = ffi::lua_rawgeti(l, 2, 1) == ffi::LUA_TTABLE;
        ffi::lua_pop(l, 1);
        if grouped {
            let count = sequence(l, SMALL, c"batch_limit")?;
            // Pay for the native entry once, then for each request header.
            budget.requests = count;
            budget.charge((20 * count) as u32)?;
            return if count <= 4 {
                group::<4>(l, budget, count, format)
            } else if count <= 8 {
                group::<8>(l, budget, count, format)
            } else {
                group::<SMALL>(l, budget, count, format)
            };
        }
        let req = request(l, budget, format)?;
        let max = req.query.limit();
        ffi::lua_rawgeti(l, -1, 6);
        let n = sequence(l, max, c"target_limit")?;
        ffi::lua_pop(l, 1);
        let exclusions = exclusions(l, max, format)?;
        // A zero-result request still validates every pair but never needs a sorted list.
        if req.cap <= 1 {
            single::<ARENA, 1>(l, req, n, exclusions, budget)
        } else if n.max(exclusions) <= SMALL {
            single::<SMALL, SMALL>(l, req, n, exclusions, budget)
        } else {
            single::<ARENA, ARENA>(l, req, n, exclusions, budget)
        }
    }
}

unsafe fn read_exclusions(l: State, ids: &mut [u32]) -> Result<()> {
    for (i, id) in ids.iter_mut().enumerate() {
        *id = unsafe { uint(l, i + 1)? };
        if *id == 0 {
            return Err(INVALID);
        }
    }
    Ok(())
}

struct Scan<const K: usize> {
    req: Request,
    excluded: std::ops::Range<usize>,
    hits: [Hit; K],
    count: usize,
}

impl<const K: usize> Scan<K> {
    fn new(req: Request, excluded: std::ops::Range<usize>) -> Self {
        Self {
            req,
            excluded,
            hits: [Hit::default(); K],
            count: 0,
        }
    }

    fn test(&mut self, id: u32, target: &Target, scratch: &mut solids::Scratch) -> Result<()> {
        let Some(hit) = self.req.query.hit(self.req.dim, target, id, scratch)? else {
            return Ok(());
        };
        // Only a hit needs result validation and ranking. Sweeps can
        // return a normal and two witnesses in addition to the metric.
        let hit_work = match self.req.query {
            Query::Ray { .. } => 1,
            Query::Volume { .. } => self.req.volume_work(),
        };
        // Every hit pays the same ranking charge, even with a short output limit.
        scratch
            .budget
            .charge(hit_work + if K > 1 { 32 } else { 0 })?;
        if std::iter::once(&hit.metric)
            .chain(hit.vectors().iter().flatten())
            .any(|x| !x.is_finite() || x.is_subnormal())
        {
            return Err(INVALID);
        }
        if self.count < K {
            self.hits[self.count] = hit;
            self.count += 1;
        } else if self.req.order(&hit, &self.hits[0]).is_lt() {
            self.hits[0] = hit;
        }
        Ok(())
    }

    unsafe fn push(&mut self, l: State) {
        let result = self.count.min(self.req.cap);
        if K > 1 {
            let order = |a: &Hit, b: &Hit| self.req.order(a, b);
            if result < self.count {
                self.hits[..self.count].select_nth_unstable_by(result, order);
            }
            self.hits[..result].sort_unstable_by(order);
        }
        let result = &self.hits[..result];
        unsafe {
            ffi::lua_createtable(l, result.len() as _, 0);
            for (i, h) in result.iter().enumerate() {
                push_hit(l, h, self.req.dim, None);
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
        }
    }
}

impl Request {
    // Price a selected pair before calling Parry, and the same amount
    // again for a hit. 3D casts and witness transforms cost more than 2D.
    fn volume_work(&self) -> u32 {
        if self.dim == 3 { 12 } else { 6 }
    }

    fn group_is_sweep(&self, header: &mut Budget<'_>) -> Result<bool> {
        if self.cap != 1 {
            return header.field("limit", Err(UNSUPPORTED));
        }
        match self.query {
            Query::Ray { .. } => Ok(false),
            Query::Volume {
                op: Op::Sweep,
                source: Body::Rect(..) | Body::Box(..) | Body::Capsule2(..) | Body::Capsule3(..),
                ..
            } => Ok(true),
            _ => header.field("body", Err(UNSUPPORTED)),
        }
    }

    fn order(&self, a: &Hit, b: &Hit) -> std::cmp::Ordering {
        let metric = a.metric.total_cmp(&b.metric);
        let deepest = matches!(
            self.query,
            Query::Volume {
                op: Op::Contact,
                ..
            }
        );
        (if deepest { metric.reverse() } else { metric }).then(a.id.cmp(&b.id))
    }
}

// Validate every target once, even after a zero-distance hit or when no
// request selected it. A group can mix rays with box and capsule sweeps.
unsafe fn scan<const N: usize, const K: usize>(
    l: State,
    n: usize,
    rows: &mut [Scan<K>],
    excluded: &[u32],
    budget: &mut Budget,
) -> Result<()> {
    let mut ids = [0; N];
    let buffers = &budget.meter.queries;
    let mut cloud = hull::Cloud::new(buffers.points.take());
    let mut scratch = solids::Scratch::new(budget);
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
    unsafe {
        for i in 0..n {
            ffi::lua_rawgeti(l, -1, (i + 1) as _);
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
            if fields < 5 || id == 0 || ids[..i].contains(&id) {
                return Err(INVALID);
            }
            ids[i] = id;
            // Pay once for decoding. Each pair of rows pays for filtering
            // and simple slab tests. Posed rays, hulls and sweeps cost extra.
            let decode = if fields == 6 { 16 } else { 10 };
            scratch
                .budget
                .charge(decode + rows.len().div_ceil(2) as u32)?;
            let mut target = Target::read(l, dim, has_ray, fields, &mut cloud, scratch.budget)?;
            // Convert min/max once for all sweeps, even if every sweep masks
            // this box. Reconstructing the endpoints would change ray hits.
            let converted = match target {
                Target::Bounds(lo, hi) if volumes => Some(Target::Body(Body::bounds(dim, lo, hi)?)),
                _ => None,
            };
            let mut hull_bounds = None;
            let bounds = match converted.as_ref().unwrap_or(&target) {
                Target::Body(body) if sweeps => body.box_bounds(None),
                _ => None,
            };
            let ray_cost = match target {
                Target::Bounds(..) => 0,
                _ if fields == 6 => 4,
                _ => 2,
            };
            for row in &mut *rows {
                if category & row.req.mask != 0 && !excluded[row.excluded.clone()].contains(&id) {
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
                    row.test(id, shape, &mut scratch)?;
                }
            }
            ffi::lua_pop(l, 1);
        }
    }
    recycle(&buffers.points, cloud.points);
    recycle(&buffers.contacts, scratch.manifold.points);
    Ok(())
}

unsafe fn single<const N: usize, const K: usize>(
    l: State,
    req: Request,
    n: usize,
    exclusions: usize,
    budget: &mut Budget,
) -> Result<()> {
    const {
        assert!(K == 1 || K == N);
        assert!(size_of::<Scan<K>>() <= ROW + (K - 1) * HIT);
    }
    let volumes = usize::from(matches!(req.query, Query::Volume { .. }));
    let contacts = match req.query {
        Query::Volume {
            op: Op::Sweep | Op::Contact,
            source: Body::Box(..) | Body::Capsule3(..),
            ..
        } => solids::SCRATCH_BYTES,
        _ => 0,
    };
    let workspace = 2 * N * size_of::<u32>() + ROW + (K - 1) * HIT + contacts;
    budget.reserve(n, workspace, volumes, exclusions)?;
    unsafe {
        let mut ids = [0; N];
        read_exclusions(l, &mut ids[..exclusions])?;
        ffi::lua_pop(l, 1);
        let mut row = Scan::<K>::new(req, 0..exclusions);
        ffi::lua_rawgeti(l, -1, 6);
        scan::<N, K>(l, n, std::slice::from_mut(&mut row), &ids, budget)?;
        row.push(l);
    }
    Ok(())
}

// A dense list of ordinary nearest requests. Slot 3 holds the shared Luau
// table until the scan returns. No table handle or state survives this call.
unsafe fn group<const M: usize>(
    l: State,
    budget: &mut Budget,
    count: usize,
    format: Format,
) -> Result<()> {
    const {
        assert!(size_of::<Scan<1>>() <= ROW);
    }
    unsafe {
        ffi::lua_rawgeti(l, 2, 1);
        budget.group_row = Some(1);
        let first = request(l, budget, format)?;
        let mut sweeps = usize::from(first.group_is_sweep(budget)?);
        let mut total = budget.field("exclude", exclusions(l, ARENA, format))?;
        ffi::lua_pop(l, 1);
        let mut rows: [Scan<1>; M] = std::array::from_fn(|_| Scan::new(first, 0..total));
        let rows = &mut rows[..count];
        format.shared(6, c"targets").get(l);
        ffi::lua_remove(l, -2);
        for (i, row) in rows.iter_mut().enumerate().skip(1) {
            ffi::lua_rawgeti(l, 2, (i + 1) as _);
            budget.group_row = Some(i + 1);
            let req = request(l, budget, format)?;
            if req.dim != first.dim {
                return budget.field("dimension", Err(UNSUPPORTED));
            }
            sweeps += usize::from(req.group_is_sweep(budget)?);
            if format == Format::Compact {
                ffi::lua_rawgeti(l, -1, 6);
                if ffi::lua_rawequal(l, 3, -1) == 0 {
                    return budget.field("targets", Err(c"target_set"));
                }
                ffi::lua_pop(l, 1);
            }
            let start = total;
            total += budget.field("exclude", exclusions(l, ARENA, format))?;
            *row = Scan::new(req, start..total);
            ffi::lua_pop(l, 2);
        }
        budget.group_row = Some(1);
        let n = budget.field("targets", sequence(l, ARENA, c"target_limit"))?;
        let contacts = if sweeps != 0 && first.dim == 3 {
            solids::SCRATCH_BYTES
        } else {
            0
        };
        let workspace = (ARENA + total) * size_of::<u32>() + M * ROW + contacts;
        budget.reserve(n, workspace, sweeps, total)?;
        // A driver usually excludes only itself. Pack all the lists into one
        // reservation, then release it before allocating any guest tables.
        let slot = &budget.meter.queries.excluded;
        let mut ids = slot.take();
        ids.reserve_exact(total);
        ids.resize(total, 0);
        for (i, row) in rows.iter().enumerate() {
            if !row.excluded.is_empty() {
                ffi::lua_rawgeti(l, 2, (i + 1) as _);
                format.key(8, c"exclude").get(l);
                budget.group_row = Some(i + 1);
                budget.field(
                    "exclude",
                    read_exclusions(l, &mut ids[row.excluded.clone()]),
                )?;
                ffi::lua_pop(l, 2);
            }
        }
        scan::<ARENA, 1>(l, n, rows, &ids, budget)?;
        recycle(slot, ids);
        ffi::lua_createtable(l, count as _, 0);
        for (i, row) in rows.iter_mut().enumerate() {
            match format {
                Format::Compact => row.push(l),
                Format::Named if row.count == 0 => ffi::lua_pushboolean(l, 0),
                Format::Named => {
                    let names: &[&CStr] = if matches!(row.req.query, Query::Ray { .. }) {
                        &[c"distance", c"id", c"normal"]
                    } else {
                        &[
                            c"fraction",
                            c"id",
                            c"normal",
                            c"source_point",
                            c"target_point",
                        ]
                    };
                    push_hit(l, &row.hits[0], row.req.dim, Some(names));
                }
            }
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        Ok(())
    }
}

unsafe fn push_hit(l: State, hit: &Hit, dim: usize, names: Option<&[&CStr]>) {
    unsafe {
        let vectors = hit.vectors();
        let fields = (2 + vectors.len()) as _;
        if names.is_some() {
            ffi::lua_createtable(l, 0, fields);
        } else {
            ffi::lua_createtable(l, fields, 0);
        }
        let put = |i: usize| match names {
            None => ffi::lua_rawseti(l, -2, (i + 1) as _),
            Some(keys) => ffi::lua_rawsetfield(l, -2, keys[i].as_ptr()),
        };
        ffi::lua_pushnumber(l, hit.id.into());
        put(1);
        ffi::lua_pushnumber(l, hit.metric.into());
        put(0);
        for (i, v) in vectors.iter().enumerate() {
            ffi::lua_createtable(l, dim as _, 0);
            for (j, x) in v[..dim].iter().enumerate() {
                ffi::lua_pushnumber(l, (*x).into());
                ffi::lua_rawseti(l, -2, (j + 1) as _);
            }
            put(i + 2);
        }
    }
}

// Only installed by Vm::new, whose boxed Meter outlives every protected
// call. Only the trusted wrapper supplies the phase bit or a checked group.
pub(crate) unsafe extern "C-unwind" fn query(l: State) -> i32 {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        let before = meter.remaining();
        let mut budget = Budget::new(meter);
        let result = cast(l, &mut budget);
        if ffi::lua_toboolean(l, 1) != 0 {
            crate::game::Diagnostics::query(
                l,
                budget.requests,
                budget.targets,
                budget.cost,
                before,
                budget.refused,
            );
        }
        if let Err(status) = result {
            ffi::lua_pushnil(l);
            if status == WORK {
                ffi::lua_error(l);
            }
            ffi::lua_pushstring(l, status.as_ptr());
            if let Some(Refusal::Field(row, field)) = budget.refused {
                ffi::lua_pushinteger(l, row as _);
                ffi::lua_pushlstring(l, field.as_ptr().cast(), field.len());
                return 4;
            }
        } else {
            ffi::lua_pushnil(l);
        }
        2
    }
}

#[test]
fn optional_ray_normals_preserve_distance_bits() {
    let bits = |entry: Option<(f32, [f32; 3])>| entry.map(|(t, _)| t.to_bits());
    for (dim, body) in [
        (2, Body::rect([0.0; 3], [1.0; 3], 0.75)),
        (2, Body::capsule(2, [0.0; 3], [0.25, 0.75, 0.0], 0.5)),
        (3, Body::capsule(3, [0.0; 3], [0.25, 0.75, 0.125], 0.5)),
        (
            3,
            Body::cuboid([0.0; 3], [1.0; 3], [0.25, 0.5, 0.0, 1.0]).unwrap(),
        ),
    ] {
        for side in [-1.0, 1.0] {
            for (origin, direction) in [
                ([2.0 * side, 1.0, 0.0], [-side, 0.0, 0.0]),
                ([2.0 * side, 2.0, 0.0], [-side, -1.0, 0.0]),
                ([0.0; 3], [side, -1.0, 0.0]),
                ([1.5 * side, -5e5, 0.0], [-1e-6 * side, 1.0, 0.0]),
            ] {
                let ray = BoxRay::new(dim, origin, direction).unwrap();
                for limit in [0.0, 1.0_f32.next_down(), 1.0, 1.0_f32.next_up(), 1e6] {
                    let bounds = |normal| ray.cast([-1.0; 3], [1.0; 3], limit, normal);
                    assert_eq!(bits(bounds(false)), bits(bounds(true)));
                    let posed = |normal| body.ray(&ray, limit, normal).unwrap();
                    assert_eq!(bits(posed(false)), bits(posed(true)));
                }
            }
        }
    }
}
