//! Raw access inside the protected Game call, not mlua handles
//! that would outlive a restored arena. No guest callbacks or retained host state.
mod balls;
mod solids;
use super::{parry_boxes::BoxRay, valid};
use crate::host::Meter;
use balls::{Ball, Op};
use mlua::ffi;
use solids::Body;
use std::ffi::CStr;

type State = *mut ffi::lua_State;
type Result<T> = std::result::Result<T, &'static CStr>;
const INVALID: &CStr = c"invalid";
const UNSUPPORTED: &CStr = c"unsupported";
const SMALL: usize = 16;
const ARENA: usize = 64;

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
        if vectors[0] != [0.0; D] {
            self.geometry = Geometry::Contact(vectors.map(|v| {
                let mut xyz = [0.0; 3];
                xyz[..D].copy_from_slice(&v);
                xyz.map(|x| x + 0.0)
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
    },
}

enum Target {
    Bounds([f32; 3], [f32; 3]),
    Body(Body),
}

impl Query {
    // Validate the whole record, even for a masked or excluded target.
    unsafe fn target(&self, l: State, dim: usize, fields: usize) -> Result<Target> {
        unsafe {
            let ray = matches!(self, Self::Ray { .. });
            let is_box = tag(l, 1, |name| match name {
                b"box" => Some(true),
                b"ball" if !ray => Some(false),
                _ => None,
            })?;
            let p = vector(l, 4, dim)?;
            if !is_box {
                if fields != 5 {
                    return Err(INVALID);
                }
                return Ok(Target::Body(Body::Ball(Ball {
                    center: p,
                    radius: radius(l, 5)?,
                })));
            }
            if fields == 6 {
                return Ok(Target::Body(posed(l, p, 5, dim)?));
            }
            // Preserve the unsupported radius-shaped target with a box tag.
            if !ray {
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
            if ray {
                // Keep exact min/max on the existing slab path.
                Ok(Target::Bounds(p, hi))
            } else {
                Ok(Target::Body(Body::bounds(dim, p, hi)?))
            }
        }
    }

    fn hit(
        &self,
        dim: usize,
        target: Target,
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
                    Target::Bounds(lo, hi) => ray.cast(lo, hi, *limit),
                    Target::Body(shape) => shape.ray(ray, *limit)?,
                };
                let Some((distance, face)) = entry else {
                    return Ok(None);
                };
                if !(0.0..=*limit).contains(&distance) {
                    return Err(INVALID);
                }
                hit.metric = distance + 0.0;
                if *normal && face != [0.0; 3] {
                    hit.geometry = Geometry::Normal(face.map(|x| x + 0.0));
                }
                Ok(Some(hit))
            }
            Self::Volume { op, source, motion } => {
                let Target::Body(other) = target else {
                    return Err(INVALID);
                };
                if let (Body::Ball(a), Body::Ball(b)) = (*source, other) {
                    balls::hit(dim, *op, a, *motion, b, hit)
                } else {
                    solids::hit(*op, *source, *motion, other, hit, scratch)
                }
            }
        }
    }
}

unsafe fn posed(l: State, center: [f32; 3], start: usize, dim: usize) -> Result<Body> {
    unsafe {
        let half = vector(l, start, dim)?;
        if half[..dim].iter().any(|&x| x <= 0.0) {
            return Err(INVALID);
        }
        if dim == 2 {
            Ok(Body::rect(center, half, component(number(l, start + 1)?)?))
        } else {
            Body::cuboid(center, half, components(l, start + 1, 4)?)
        }
    }
}

unsafe fn source(l: State, dim: usize, center: [f32; 3]) -> Result<Body> {
    unsafe {
        let kind = ffi::lua_rawgeti(l, -1, 4);
        if kind == ffi::LUA_TTABLE {
            if sequence(l, 3, INVALID)? != 3 {
                return Err(INVALID);
            }
            tag(l, 1, |name| (name == b"box").then_some(()))?;
            let shape = posed(l, center, 2, dim)?;
            ffi::lua_pop(l, 1);
            Ok(shape)
        } else {
            ffi::lua_pop(l, 1);
            Ok(Body::Ball(Ball {
                center,
                radius: radius(l, 4)?,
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
                valid_keys &= (1.0..=max as f64).contains(&k) && k.fract() == 0.0;
                if valid_keys {
                    highest = highest.max(k as usize);
                    visit(k as usize - 1)?;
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

unsafe fn number(l: State, index: usize) -> Result<f64> {
    unsafe {
        if ffi::lua_rawgeti(l, -1, index as _) != ffi::LUA_TNUMBER {
            return Err(INVALID);
        }
        let n = ffi::lua_tonumber(l, -1);
        ffi::lua_pop(l, 1);
        Ok(n)
    }
}

unsafe fn uint(l: State, index: usize) -> Result<u32> {
    let n = unsafe { number(l, index)? };
    (n == f64::from(n as u32))
        .then_some(n as u32)
        .ok_or(INVALID)
}

fn component(n: f64) -> Result<f32> {
    let x = n as f32;
    (valid(x) && (n == 0.0 || x != 0.0))
        .then_some(x + 0.0)
        .ok_or(INVALID)
}

unsafe fn vector(l: State, index: usize, dim: usize) -> Result<[f32; 3]> {
    unsafe { components(l, index, dim) }
}

unsafe fn components<const N: usize>(l: State, index: usize, dim: usize) -> Result<[f32; N]> {
    unsafe {
        ffi::lua_rawgeti(l, -1, index as _);
        debug_assert!(dim <= N);
        let mut v = [0.0; N];
        let count = entries(l, dim, INVALID, |i| {
            if ffi::lua_type(l, -1) != ffi::LUA_TNUMBER {
                return Err(INVALID);
            }
            v[i] = component(ffi::lua_tonumber(l, -1))?;
            Ok(())
        })?;
        if count != dim {
            return Err(INVALID);
        }
        ffi::lua_pop(l, 1);
        Ok(v)
    }
}

unsafe fn radius(l: State, index: usize) -> Result<f32> {
    let r = component(unsafe { number(l, index)? })?;
    (r > 0.0).then_some(r).ok_or(INVALID)
}

unsafe fn cast(l: State, meter: &Meter) -> Result<()> {
    unsafe {
        if ffi::lua_gettop(l) != 2 || ffi::lua_toboolean(l, 1) == 0 {
            return Err(INVALID);
        }
        let fields = sequence(l, 10, INVALID)?;
        if fields < 9 {
            return Err(INVALID);
        }
        let op = tag(l, 1, |name| match name {
            b"ray" => Some(None),
            b"overlap" => Some(Some(Op::Overlap)),
            b"contact" => Some(Some(Op::Contact)),
            b"sweep" => Some(Some(Op::Sweep)),
            _ => None,
        })?;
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
        let dim = uint(l, 2)? as usize;
        if !matches!(dim, 2 | 3) {
            return Err(UNSUPPORTED);
        }
        let origin = vector(l, 3, dim)?;
        let mask = uint(l, 7)?;
        let cap = uint(l, 9)? as usize;
        let query = if let Some(op) = op {
            if fields != 9 {
                return Err(INVALID);
            }
            let motion = vector(l, 5, dim)?;
            if op != Op::Sweep && motion != [0.0; 3] {
                return Err(INVALID);
            }
            Query::Volume {
                op,
                source: source(l, dim, origin)?,
                motion,
            }
        } else {
            let normal = fields == 10;
            if normal {
                tag(l, 10, |name| (name == b"normal").then_some(()))?;
            }
            let direction = vector(l, 4, dim)?;
            let limit = component(number(l, 5)?)?;
            if limit < 0.0 {
                return Err(INVALID);
            }
            let ray = BoxRay::new(dim, origin, direction).ok_or(INVALID)?;
            Query::Ray { ray, limit, normal }
        };
        let max = match query {
            Query::Volume {
                source: Body::Ball(_),
                ..
            } => SMALL,
            _ => ARENA,
        };
        if cap > max {
            return Err(c"hit_limit");
        }
        ffi::lua_rawgeti(l, -1, 6);
        let n = sequence(l, max, c"target_limit")?;
        ffi::lua_pop(l, 1);
        ffi::lua_rawgeti(l, -1, 8);
        let exclusions = sequence(l, max, c"exclusion_limit")?;
        let slots = n.max(exclusions);
        let capacity = if slots <= SMALL { SMALL } else { ARENA };
        // Validate and cast every candidate. Only a sorted prefix needs
        // to retain a possible hit for each one.
        let results = cap.min(n);
        let (reserved, retained) = if cap == 1 {
            (slots.max(SMALL), results)
        } else {
            (capacity, n)
        };
        let (bytes, work) = match query {
            // Preserve observable admission for the original requests.
            Query::Ray { normal: false, .. } if slots <= SMALL => (1024 + 128 * n, 96 * n),
            Query::Volume {
                source: Body::Ball(_),
                ..
            } => (1280 + 448 * n, 192 * n),
            Query::Ray { normal, .. } => {
                let output = results * if normal { 256 } else { 128 };
                (64 * reserved + output, 64 * n + 32 * retained)
            }
            Query::Volume { op, .. } => {
                let contact = if dim == 3 && op != Op::Overlap {
                    solids::SCRATCH_BYTES
                } else {
                    0
                };
                (
                    64 * reserved + contact + 448 * results,
                    128 * n + 32 * retained,
                )
            }
        };
        if !meter.reserve_query(bytes) {
            return Err(c"budget");
        }
        charge(l, meter, work as u32);
        let batch = Batch {
            query,
            dim,
            mask,
            cap,
            n,
            exclusions,
        };
        if cap == 1 {
            batch.scan::<ARENA, 1>(l)
        } else if capacity == SMALL {
            batch.scan::<SMALL, SMALL>(l)
        } else {
            batch.scan::<ARENA, ARENA>(l)
        }
    }
}

struct Batch {
    query: Query,
    dim: usize,
    mask: u32,
    cap: usize,
    n: usize,
    exclusions: usize,
}

impl Batch {
    unsafe fn scan<const N: usize, const K: usize>(&self, l: State) -> Result<()> {
        // Even the minimum reservation holds both ID sets and a single hit.
        const {
            assert!(K == 1 || K == N);
            let slots = if K == 1 { SMALL } else { N };
            assert!(K * size_of::<Hit>() + 2 * N * size_of::<u32>() <= 64 * slots);
        }
        let deepest = matches!(
            self.query,
            Query::Volume {
                op: Op::Contact,
                ..
            }
        );
        let order = |a: &Hit, b: &Hit| {
            let metric = a.metric.total_cmp(&b.metric);
            (if deepest { metric.reverse() } else { metric }).then(a.id.cmp(&b.id))
        };
        unsafe {
            let mut excluded = [0; N];
            let excluded = &mut excluded[..self.exclusions];
            for (i, id) in excluded.iter_mut().enumerate() {
                *id = uint(l, i + 1)?;
                if *id == 0 {
                    return Err(INVALID);
                }
            }
            ffi::lua_pop(l, 1);
            ffi::lua_rawgeti(l, -1, 6);
            let mut ids = [0; N];
            let mut hits = [Hit::default(); K];
            let mut count = 0;
            let mut scratch = solids::Scratch::new();
            for i in 0..self.n {
                ffi::lua_rawgeti(l, -1, (i + 1) as _);
                let fields = sequence(l, 6, INVALID)?;
                if fields < 5 {
                    return Err(INVALID);
                }
                let id = uint(l, 2)?;
                if id == 0 || ids[..i].contains(&id) {
                    return Err(INVALID);
                }
                ids[i] = id;
                let selected = uint(l, 3)? & self.mask != 0 && !excluded.contains(&id);
                let target = self.query.target(l, self.dim, fields)?;
                if selected && let Some(hit) = self.query.hit(self.dim, target, id, &mut scratch)? {
                    if std::iter::once(&hit.metric)
                        .chain(hit.vectors().iter().flatten())
                        .any(|x| !x.is_finite() || x.is_subnormal())
                    {
                        return Err(INVALID);
                    }
                    if count < K {
                        hits[count] = hit;
                        count += 1;
                    } else if order(&hit, &hits[0]).is_lt() {
                        hits[0] = hit;
                    }
                }
                ffi::lua_pop(l, 1);
            }
            if K > 1 {
                hits[..count].sort_unstable_by(order);
            }
            drop(scratch);
            let result = &hits[..count.min(self.cap)];
            ffi::lua_createtable(l, result.len() as _, 0);
            for (i, h) in result.iter().enumerate() {
                push_hit(l, h, self.dim);
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
            Ok(())
        }
    }
}

unsafe fn push_hit(l: State, hit: &Hit, dim: usize) {
    unsafe {
        let vectors = hit.vectors();
        ffi::lua_createtable(l, (2 + vectors.len()) as _, 0);
        ffi::lua_pushnumber(l, hit.metric.into());
        ffi::lua_rawseti(l, -2, 1);
        ffi::lua_pushnumber(l, hit.id.into());
        ffi::lua_rawseti(l, -2, 2);
        for (i, v) in vectors.iter().enumerate() {
            ffi::lua_createtable(l, dim as _, 0);
            for (j, x) in v[..dim].iter().enumerate() {
                ffi::lua_pushnumber(l, (*x).into());
                ffi::lua_rawseti(l, -2, (j + 1) as _);
            }
            ffi::lua_rawseti(l, -2, (i + 3) as _);
        }
    }
}

// Shared work exhaustion stops Game; only scratch refusal is recoverable.
unsafe fn charge(l: State, meter: &Meter, units: u32) {
    if meter.charge(units).is_err() {
        unsafe {
            ffi::lua_pushnil(l);
            ffi::lua_error(l);
        }
    }
}

// Only installed by Vm::new, whose boxed Meter outlives every protected
// call. The trusted wrapper supplies the phase bit, never a guest grant.
pub(crate) unsafe extern "C-unwind" fn query(l: State) -> i32 {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        charge(l, meter, 128);
        if let Err(status) = cast(l, meter) {
            ffi::lua_pushnil(l);
            ffi::lua_pushstring(l, status.as_ptr());
        } else {
            ffi::lua_pushnil(l);
        }
        2
    }
}
