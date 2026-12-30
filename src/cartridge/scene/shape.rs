//! Authoring accepts collision geometry only from an explicit shape table.
//! Mesh scale affects the visual placement. Collider sizes are in metres.
use super::{number, unit_rotation};
use crate::collision::game::{Kind, component};
use glam::{DQuat, DVec3};
use toml_edit::{Array, Item, TableLike, Value};

type Bake<T> = Result<T, &'static str>;

fn array<const N: usize>(value: &Array) -> Bake<[f64; N]> {
    if value.len() != N {
        return Err("wrong number of shape components");
    }
    let mut v = [0.; N];
    for (out, x) in v.iter_mut().zip(value.iter()) {
        *out = number(x).ok_or("expected finite shape components")?;
    }
    Ok(v)
}

fn xyz(v: [f64; 3]) -> Bake<[f32; 3]> {
    let f = |n| component(n).map_err(|_| "shape coordinate out of range");
    Ok([f(v[0])?, f(v[1])?, f(v[2])?])
}

fn word(v: Option<&Value>) -> Bake<u32> {
    v.and_then(Value::as_integer)
        .and_then(|n| n.try_into().ok())
        .ok_or("expected an unsigned 32-bit shape ID, category or index")
}

fn id(t: &dyn TableLike) -> Bake<u32> {
    word(t.get("id").and_then(Item::as_value))
}

fn count(n: usize) -> Bake<[u8; 4]> {
    u32::try_from(n)
        .map(u32::to_le_bytes)
        .map_err(|_| "shape data too large for the cartridge")
}

pub(super) fn encode(
    t: &dyn TableLike,
    position: DVec3,
    rotation: DQuat,
    out: &mut Vec<u8>,
) -> Bake<()> {
    write(t, position, rotation, None, out)
}

fn write(
    t: &dyn TableLike,
    position: DVec3,
    rotation: DQuat,
    parent: Option<u32>,
    out: &mut Vec<u8>,
) -> Bake<()> {
    let kind = t
        .get("kind")
        .and_then(Item::as_str)
        .and_then(|v| Kind::read(v.as_bytes()))
        .ok_or("expected a box, ball, capsule, hull, compound or mesh")?;
    if parent.is_some() && matches!(kind, Kind::Compound | Kind::Mesh) {
        return Err("a compound child must be a box, ball, capsule or hull");
    }
    let fields: &[&str] = match kind {
        Kind::Box => &["half"],
        Kind::Ball => &["radius"],
        Kind::Capsule => &["axis", "radius"],
        Kind::Hull => &["points"],
        Kind::Mesh => &["vertices", "faces"],
        Kind::Compound => &["children"],
    };
    if t.iter().any(|(k, _)| {
        !matches!(k, "id" | "category" | "kind" | "translation" | "rotation")
            && !fields.contains(&k)
    }) {
        return Err("unexpected field for this shape kind");
    }
    let category = match (t.get("category"), parent) {
        (None, Some(mask)) => mask,
        (value, _) => word(value.and_then(Item::as_value))?,
    };
    let list = |key| {
        t.get(key)
            .and_then(Item::as_array)
            .ok_or("missing shape array or wrong type")
    };
    let triple = |key| array::<3>(list(key)?);
    let center = if t.contains_key("translation") {
        position + rotation * DVec3::from_array(triple("translation")?)
    } else {
        position
    };
    let rot = if t.contains_key("rotation") {
        rotation * unit_rotation(array(list("rotation")?)?).ok_or("invalid shape rotation")?
    } else {
        rotation
    };
    let r = rot.normalize();
    if !r.is_finite() {
        return Err("invalid shape rotation");
    }
    let quat = || {
        r.to_array()
            .map(|v| component(v).expect("unit quaternion"))
            .into_iter()
            .flat_map(f32::to_le_bytes)
    };
    out.extend(id(t)?.to_le_bytes());
    out.extend(category.to_le_bytes());
    out.push(kind as u8);
    if !matches!(kind, Kind::Compound | Kind::Mesh) {
        out.extend(
            xyz(center.to_array())?
                .into_iter()
                .flat_map(f32::to_le_bytes),
        );
    }
    match kind {
        Kind::Box => {
            out.extend(xyz(triple("half")?)?.into_iter().flat_map(f32::to_le_bytes));
            out.extend(quat());
        }
        Kind::Ball | Kind::Capsule => {
            if kind == Kind::Capsule {
                let axis = r * DVec3::from_array(triple("axis")?);
                out.extend(xyz(axis.to_array())?.into_iter().flat_map(f32::to_le_bytes));
            }
            let radius = t
                .get("radius")
                .and_then(Item::as_value)
                .and_then(number)
                .ok_or("expected a shape radius in metres")?;
            out.extend(
                component(radius)
                    .map_err(|_| "invalid shape radius")?
                    .to_le_bytes(),
            );
        }
        Kind::Compound => {
            let mut children: Vec<(u32, &dyn TableLike)> = Vec::new();
            if let Some(rows) = t.get("children").and_then(Item::as_array_of_tables) {
                for row in rows {
                    children.push((id(row)?, row));
                }
            } else {
                for row in list("children")? {
                    let table = row
                        .as_inline_table()
                        .ok_or("expected a shape table in children")?;
                    children.push((id(table)?, table));
                }
            }
            children.sort_unstable_by_key(|(i, _)| *i);
            out.extend(count(children.len())?);
            for (_, c) in children {
                write(c, center, r, Some(category), out)?;
            }
        }
        Kind::Hull | Kind::Mesh => {
            let hull = kind == Kind::Hull;
            let vertices = list(if hull { "points" } else { "vertices" })?;
            let mut points = Vec::with_capacity(vertices.len());
            for row in vertices {
                let v = array(row.as_array().ok_or("expected a list of XYZ vertices")?)?;
                points.push(xyz(if hull {
                    v
                } else {
                    (center + r * DVec3::from_array(v)).to_array()
                })?);
            }
            if hull {
                out.extend(quat());
                points.sort_unstable_by(|a, b| a.partial_cmp(b).unwrap());
                points.dedup();
            }
            out.extend(count(points.len())?);
            out.extend(points.into_iter().flatten().flat_map(f32::to_le_bytes));
            if !hull {
                let mut faces = Vec::new();
                for face in list("faces")? {
                    let a = face
                        .as_array()
                        .filter(|a| a.len() == 4)
                        .ok_or("expected faces of the form [id, a, b, c]")?;
                    faces.push([
                        word(a.get(0))?,
                        word(a.get(1))?,
                        word(a.get(2))?,
                        word(a.get(3))?,
                    ]);
                }
                faces.sort_unstable_by_key(|f| f[0]);
                out.extend(count(faces.len())?);
                out.extend(faces.into_iter().flatten().flat_map(u32::to_le_bytes));
            }
        }
    }
    Ok(())
}
