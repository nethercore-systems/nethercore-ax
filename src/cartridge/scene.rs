//! Flat development scene. No guest code, parent pointers or geometry queries.
mod shape;
use super::{AssetBytes, budget::Reservation, export::Diagnostic, valid_id};
use crate::collision::game::baked::Shape;
use glam::{DAffine3, DQuat};
use robust::{Coord3D, orient3d};
use std::{collections::BTreeMap, rc::Rc};
use toml_edit::{Item, TableLike, Value};

// Bits in the scene header. Older scenes have only the mesh bit.
const SHAPES_V1: u8 = 2;
const NUMBER: u8 = 1;
const STRING: u8 = 2;
const RECORD: u8 = 3;
const MAX: usize = u8::MAX as usize;

pub(super) fn number(value: &Value) -> Option<f64> {
    value
        .as_float()
        .or_else(|| {
            let n = value.as_integer()?;
            ((n as f64) as i128 == i128::from(n)).then_some(n as f64)
        })
        .filter(|n| n.is_finite())
}

fn local(node: &dyn TableLike) -> Result<(DAffine3, DQuat), &'static str> {
    let read = |key, out: &mut [f64]| -> Result<(), &'static str> {
        if let Some(item) = node.get(key) {
            let a = item
                .as_array()
                .filter(|a| a.len() == out.len())
                .ok_or(key)?;
            for (v, dst) in a.iter().zip(out) {
                *dst = number(v).ok_or(key)?;
            }
        }
        Ok(())
    };
    let mut t = [0.; 3];
    let mut r = [0., 0., 0., 1.];
    let mut s = [1.; 3];
    read("translation", &mut t)?;
    read("rotation", &mut r)?;
    read("scale", &mut s)?;
    if s.contains(&0.) {
        return Err("scale");
    }
    let q = unit_rotation(r).ok_or("rotation")?;
    Ok((
        DAffine3::from_scale_rotation_translation(s.into(), q, t.into()),
        q,
    ))
}

pub(super) fn unit_rotation(r: [f64; 4]) -> Option<DQuat> {
    // Scale first so squaring a finite quaternion cannot overflow or underflow.
    let max = r.into_iter().map(f64::abs).fold(0., f64::max);
    (max > 0. && r.into_iter().all(f64::is_finite))
        .then(|| DQuat::from_array(r.map(|n| n / max)).normalize())
}

pub(crate) fn valid_world(w: &[f32; 12]) -> bool {
    // Test the stored basis, including cancellation after parent composition.
    let col = |i| Coord3D {
        x: w[i],
        y: w[i + 1],
        z: w[i + 2],
    };
    let origin = Coord3D {
        x: 0.,
        y: 0.,
        z: 0.,
    };
    w.iter().all(|x| x.is_finite()) && orient3d(col(0), col(3), col(6), origin) != 0.
}

fn text(out: &mut Vec<u8>, value: &str) -> Result<(), &'static str> {
    out.push(
        value
            .len()
            .try_into()
            .map_err(|_| "expected at most 255 UTF-8 bytes")?,
    );
    out.extend(value.as_bytes());
    Ok(())
}

#[derive(PartialEq)]
pub(super) struct Field {
    tag: u8,
    bounds: Option<(f64, f64)>,
}

pub(super) type Schema = BTreeMap<String, Field>;

fn field(item: &Item) -> Result<Field, &'static str> {
    let mut bounds = None;
    let tag = match item.as_str() {
        Some("number") => NUMBER,
        Some("string") => STRING,
        Some("record") => RECORD,
        _ => {
            let t = item
                .as_table_like()
                .filter(|t| t.get("type").and_then(Item::as_str) == Some("number"))
                .ok_or("expected number, bounded number, string or record declaration")?;
            let min = t
                .get("min")
                .ok_or("missing min. A bounded number needs both min and max")?;
            let max = t
                .get("max")
                .ok_or("missing max. A bounded number needs both min and max")?;
            if t.len() != 3 {
                return Err("a bounded number accepts only type, min and max");
            }
            let min = min
                .as_value()
                .and_then(number)
                .ok_or("min must be a finite number")?;
            let max = max
                .as_value()
                .and_then(number)
                .ok_or("max must be a finite number")?;
            if min > max {
                return Err("min must be less than or equal to max");
            }
            bounds = Some((min, max));
            NUMBER
        }
    };
    Ok(Field { tag, bounds })
}

pub(super) fn encode(
    scene: &Item,
    mesh: &[&str],
    materials: &mut super::export::materials::Catalog,
) -> Result<(Vec<u8>, Schema), Diagnostic> {
    let scene = scene
        .as_table_like()
        .ok_or_else(|| Diagnostic::located("root", None, "scene", "expected a scene table"))?;
    if let Some((key, _)) = scene
        .iter()
        .find(|&(k, _)| !matches!(k, "fields" | "records"))
    {
        return Err(Diagnostic::located(
            "scene",
            None,
            key,
            "expected fields and records only",
        ));
    }
    let records = scene
        .get("records")
        .and_then(Item::as_table_like)
        .filter(|r| (1..=MAX).contains(&r.len()))
        .ok_or_else(|| Diagnostic::located("scene", None, "records", "expected 1-255 records"))?;
    let mut nodes = BTreeMap::new();
    for (id, item) in records.iter() {
        if let Err(why) = super::check_id(id) {
            return Err(Diagnostic::located(
                "records",
                Some(id),
                "id",
                why.describe("record", id),
            ));
        }
        let node = item.as_table_like().ok_or_else(|| {
            Diagnostic::located(
                "records",
                Some(id),
                "record",
                format!("{id}: expected record"),
            )
        })?;
        if let Some((key, _)) = node.iter().find(|&(k, _)| {
            !matches!(
                k,
                "kind"
                    | "mesh"
                    | "parent"
                    | "translation"
                    | "rotation"
                    | "scale"
                    | "properties"
                    | "materials"
                    | "shape"
            )
        }) {
            return Err(Diagnostic::at("record", id, key, "unknown record field"));
        }
        let local =
            local(node).map_err(|k| Diagnostic::at("record", id, k, "invalid transform"))?;
        nodes.insert(id, (node, local));
    }
    let mut fields = BTreeMap::new();
    if let Some(item) = scene.get("fields") {
        let table = item
            .as_table_like()
            .filter(|t| t.len() <= MAX)
            .ok_or_else(|| {
                Diagnostic::located("scene", None, "fields", "expected at most 255 fields")
            })?;
        for (name, item) in table.iter() {
            if name.trim().is_empty() || name.len() > MAX {
                return Err(Diagnostic::located(
                    "fields",
                    None,
                    name,
                    "invalid property name",
                ));
            }
            let declaration = field(item).map_err(|why| {
                Diagnostic::located("fields", None, name, format!("{name:?}: {why}"))
            })?;
            fields.insert(name.to_owned(), declaration);
        }
    }
    let shapes = nodes.values().any(|(node, _)| node.contains_key("shape"));
    let flags = u8::from(!mesh.is_empty()) | if shapes { SHAPES_V1 } else { 0 };
    let mut out = vec![flags, nodes.len() as u8];
    for id in nodes.keys() {
        text(&mut out, id)?;
    }
    out.push(fields.len() as u8);
    for (key, field) in &fields {
        text(&mut out, key)?;
        out.push(field.tag);
    }
    // Resolve in parent-first order without recursion or a depth limit. No
    // progress means all remaining paths enter a cycle (missing IDs fail first).
    let mut worlds = BTreeMap::<_, (DAffine3, DQuat)>::new();
    while worlds.len() < nodes.len() {
        let before = worlds.len();
        for (&id, &(node, local)) in &nodes {
            if worlds.contains_key(id) {
                continue;
            }
            let world = if let Some(item) = node.get("parent") {
                let parent = item
                    .as_str()
                    .filter(|p| nodes.contains_key(p))
                    .ok_or_else(|| Diagnostic::at("record", id, "parent", "unknown parent"))?;
                let Some(&base) = worlds.get(parent) else {
                    continue;
                };
                // Collider sizes are explicit. Carry rigid rotation separately
                // so a visual scale or shear never stretches a collision shape.
                (base.0 * local.0, base.1 * local.1)
            } else {
                local
            };
            worlds.insert(id, world);
        }
        if before == worlds.len() {
            let mut id = *nodes.keys().find(|id| !worlds.contains_key(*id)).unwrap();
            // Every unresolved node has a checked, unresolved parent. After
            // this many hops we're on a cycle, not a descendant blocked by it.
            for _ in 0..nodes.len() - before {
                id = nodes[id].0.get("parent").and_then(Item::as_str).unwrap();
            }
            return Err(Diagnostic::at(
                "record",
                id,
                "parent",
                "cyclic parent chain",
            ));
        }
    }
    let mut collider_ids = std::collections::BTreeSet::new();
    for (record, (&id, &(node, _))) in nodes.iter().enumerate() {
        out.push(match node.get("kind").and_then(Item::as_str) {
            Some("marker") => 1,
            Some("region") => 2,
            _ => {
                return Err(Diagnostic::at(
                    "record",
                    id,
                    "kind",
                    "expected marker or region kind",
                ));
            }
        });
        let asset = match node.get("mesh") {
            None => "",
            Some(item) => item
                .as_str()
                .filter(|m| mesh.binary_search(m).is_ok())
                .ok_or_else(|| Diagnostic::at("record", id, "mesh", "unknown mesh"))?,
        };
        if let Some(slots) = node.get("materials") {
            materials.bind(record as u8, id, asset, slots)?;
        }
        text(&mut out, asset)?;
        let world = worlds[id].0.to_cols_array().map(|n| n as f32);
        if !valid_world(&world) {
            return Err(Diagnostic::at(
                "records",
                id,
                "transform",
                "invalid world transform",
            ));
        }
        out.extend(world.into_iter().flat_map(f32::to_le_bytes));
        if shapes {
            let at = out.len();
            out.extend([0; 4]);
            if let Some(item) = node.get("shape") {
                let fail = |why| Diagnostic::at("record", id, "shape", why);
                let table = item
                    .as_table_like()
                    .ok_or_else(|| fail("expected a shape table"))?;
                let (pose, rotation) = worlds[id];
                shape::encode(table, pose.translation, rotation, &mut out).map_err(fail)?;
                let asset = Shape::read(&out[at + 4..]).map_err(fail)?;
                asset.bounds().map_err(fail)?;
                if !collider_ids.insert(asset.id) {
                    return Err(fail("duplicate scene shape ID"));
                }
                let len =
                    u32::try_from(asset.bytes.len()).map_err(|_| fail("shape data too large"))?;
                out[at..at + 4].copy_from_slice(&len.to_le_bytes());
            }
        }
        let Some(values) = node.get("properties") else {
            out.push(0);
            continue;
        };
        let props = values.as_table_like().ok_or_else(|| {
            Diagnostic::located(
                "record",
                Some(id),
                "properties",
                format!("{id}: expected properties table"),
            )
        })?;
        for (key, _) in props.iter() {
            if !fields.contains_key(key) {
                if key.len() > MAX {
                    return Err(Diagnostic::located(
                        "properties",
                        Some(id),
                        key,
                        format!("{id}.\"properties\": property name too long"),
                    ));
                }
                return Err(Diagnostic::at("properties", id, key, "undeclared property"));
            }
        }
        out.push(props.len() as u8);
        for (i, (key, &Field { tag, bounds })) in fields.iter().enumerate() {
            let Some(value) = props.get(key) else {
                continue;
            };
            let error = |why: &str| Diagnostic::at("properties", id, key, why);
            out.extend([i as u8, tag]);
            match tag {
                NUMBER => {
                    let n = value
                        .as_value()
                        .and_then(number)
                        .ok_or_else(|| error("expected finite number"))?;
                    if bounds.is_some_and(|(min, max)| n < min || n > max) {
                        return Err(error("outside declared range"));
                    }
                    out.extend(n.to_le_bytes());
                }
                STRING => text(
                    &mut out,
                    value.as_str().ok_or_else(|| error("expected string"))?,
                )
                .map_err(error)?,
                RECORD => {
                    let index = nodes
                        .keys()
                        .position(|&target| Some(target) == value.as_str())
                        .ok_or_else(|| error("unknown record"))?;
                    out.push(index as u8);
                }
                _ => unreachable!(),
            }
        }
    }
    scan(&out, Some(mesh), |_| {})?;
    Ok((out, fields))
}

pub(crate) struct Scene<'a> {
    pub(super) data: &'a Rc<AssetBytes>,
    pub(super) _scratch: Reservation<'a>,
    pub work: u32,
}
impl Scene<'_> {
    pub fn shapes(&self) -> Option<Rc<AssetBytes>> {
        (self.data.data()[0] & SHAPES_V1 != 0).then(|| self.data.clone())
    }

    pub fn visit(&self, visit: impl FnMut(Record<'_>)) {
        scan(self.data.data(), None, visit).expect("validated immutable scene");
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Property<'a> {
    Number(f64),
    Text(&'a str),
}
pub(crate) struct Collider<'a> {
    pub shape: Shape<'a>,
    pub bounds: parry3d::bounding_volume::Aabb,
    /// Offset of the length word inside the immutable scene.
    pub offset: usize,
}

pub(crate) struct Record<'a> {
    pub ordinal: u8,
    pub shape: Option<Collider<'a>>,
    pub id: &'a str,
    pub kind: &'static str,
    pub mesh: &'a str,
    pub world: [f32; 12],
    pub properties: &'a [(&'a str, Property<'a>)],
}

type Ids<'a> = [&'a str; MAX];
type Fields<'a> = [(&'a str, u8); MAX];
type Properties<'a> = [(&'a str, Property<'a>); MAX];
// robust 1.2.0 orient3dadapt: two 192-word expansions plus intermediates.
pub(super) const BASIS_SCRATCH: usize = size_of::<[f64; 2 * 192 + 192]>();
pub(super) const SCRATCH: usize = size_of::<Ids>()
    + size_of::<Fields>()
    + size_of::<Properties>()
    + size_of::<Record>()
    + size_of::<[u32; MAX]>()
    + BASIS_SCRATCH
    + size_of::<super::StaticMesh>();

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take<const N: usize>(&mut self) -> Result<[u8; N], &'static str> {
        let (v, tail) = self.0.split_first_chunk().ok_or("truncated scene")?;
        self.0 = tail;
        Ok(*v)
    }
    fn byte(&mut self) -> Result<u8, &'static str> {
        Ok(self.take::<1>()?[0])
    }
    fn text(&mut self) -> Result<&'a str, &'static str> {
        let n = usize::from(self.byte()?);
        let (v, tail) = self.0.split_at_checked(n).ok_or("truncated scene text")?;
        self.0 = tail;
        std::str::from_utf8(v).map_err(|_| "invalid scene text")
    }
}

// Borrow bounded directories and one row. No allocation or traversal of a
// guest-supplied graph. References resolve only to already validated IDs.
pub(super) fn scan(
    bytes: &[u8],
    mesh: Option<&[&str]>,
    mut visit: impl FnMut(Record<'_>),
) -> Result<u32, &'static str> {
    let mut r = Cursor(bytes);
    let presence = r.byte()?;
    let shapes = presence & SHAPES_V1 != 0;
    if presence > 3 || mesh.is_some_and(|ids| presence & 1 != u8::from(!ids.is_empty())) {
        return Err("scene mesh presence mismatch");
    }
    let count = usize::from(r.byte()?);
    if count == 0 || count > r.0.len() / (2 + 51) {
        return Err("invalid scene record count");
    }
    let mut ids: Ids = [""; MAX];
    let ids = &mut ids[..count];
    let mut previous = "";
    for id in &mut *ids {
        *id = r.text()?;
        if !valid_id(id) || *id <= previous {
            return Err("invalid or unordered scene ID");
        }
        previous = id;
    }
    let mut fields: Fields = [("", 0); MAX];
    let field_count = usize::from(r.byte()?);
    if field_count > r.0.len() / 3 {
        return Err("invalid scene field count");
    }
    let fields = &mut fields[..field_count];
    previous = "";
    for (name, tag) in &mut *fields {
        *name = r.text()?;
        *tag = r.byte()?;
        if name.trim().is_empty() || *name <= previous || !matches!(*tag, NUMBER | STRING | RECORD)
        {
            return Err("invalid scene field declaration");
        }
        previous = name;
    }
    let mut collider_ids = [0; MAX];
    let mut props: Properties = [("", Property::Text("")); MAX];
    // Native table writes plus one unit per 16 bytes scanned/interned.
    let mut work = 1 + bytes.len().div_ceil(16);
    for (ordinal, &id) in ids.iter().enumerate() {
        let kind = match r.byte()? {
            1 => "marker",
            2 => "region",
            _ => return Err("invalid scene kind"),
        };
        let asset = r.text()?;
        if !asset.is_empty() && mesh.is_some_and(|ids| ids.binary_search(&asset).is_err()) {
            return Err("unknown scene mesh");
        }
        let mut world = [0.; 12];
        for v in &mut world {
            *v = f32::from_le_bytes(r.take()?);
        }
        if !valid_world(&world) {
            return Err("invalid scene transform");
        }
        let offset = bytes.len() - r.0.len();
        let len = if shapes {
            u32::from_le_bytes(r.take()?) as usize
        } else {
            0
        };
        let shape = if len != 0 {
            let (data, tail) = r.0.split_at_checked(len).ok_or("truncated scene shape")?;
            r.0 = tail;
            let shape = Shape::read(data)?;
            if collider_ids[..ordinal].contains(&shape.id) {
                return Err("duplicate scene shape ID");
            }
            collider_ids[ordinal] = shape.id;
            let bounds = shape.bounds()?;
            // One private lookup, frozen descriptor and its world bounds.
            work += 14;
            Some(Collider {
                shape,
                bounds,
                offset,
            })
        } else {
            None
        };
        let n = usize::from(r.byte()?);
        if n > fields.len() || n > r.0.len() / 3 {
            return Err("invalid property count");
        }
        let mut next = 0;
        for prop in &mut props[..n] {
            let index = usize::from(r.byte()?);
            let &(name, tag) = fields.get(index).ok_or("unknown scene field")?;
            if index < next || r.byte()? != tag {
                return Err("unordered or mistyped property");
            }
            next = index + 1;
            let value = match tag {
                NUMBER => {
                    let v = f64::from_le_bytes(r.take()?);
                    if !v.is_finite() {
                        return Err("non-finite scene number");
                    }
                    Property::Number(v)
                }
                STRING => Property::Text(r.text()?),
                RECORD => Property::Text(
                    ids.get(usize::from(r.byte()?))
                        .ok_or("unknown scene record")?,
                ),
                _ => unreachable!(),
            };
            *prop = (name, value);
        }
        work += 18 + n;
        visit(Record {
            ordinal: ordinal as u8,
            shape,
            id,
            kind,
            mesh: asset,
            world,
            properties: &props[..n],
        });
    }
    if shapes && collider_ids.iter().all(|&i| i == 0) {
        return Err("missing scene shapes");
    }
    if !r.0.is_empty() {
        return Err("trailing scene data");
    }
    Ok(work as u32)
}
