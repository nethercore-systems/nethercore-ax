//! Immutable shader declarations. Both directories use section-relative offsets
//! so name resolution borrows validated records without rebuilding a heap index.
mod wgsl;
pub use wgsl::{
    CacheStatus, CanvasRun, ScreenRun, ShaderCache, ShaderFrame, ShaderIssue, ShaderLimit,
    ShaderMaterial, SurfaceCache, SurfaceRun,
};
pub(super) use wgsl::{CanvasAdmission, admit};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Domain {
    Surface,
    Canvas,
    Screen,
}

/// Fixed composition points. The cartridge chooses a hook, never a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScreenStage {
    Hdr,
    Display,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Value {
    Scalar(f32),
    Vec2(#[serde(deserialize_with = "components")] [f32; 2]),
    Vec3(#[serde(deserialize_with = "components")] [f32; 3]),
    Vec4(#[serde(deserialize_with = "components")] [f32; 4]),
    Integer(i32),
    Bool(bool),
    Color(#[serde(deserialize_with = "components")] [f32; 4]),
    Texture2d(u32),
}

/// One validated, draw-local replacement indexed by the asset directory.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edit {
    pub(crate) slot: usize,
    pub(crate) value: Value,
}

// toml_edit's fixed-array deserializer stops at N. Consume the entire
// authored sequence before narrowing so extra components never disappear.
fn components<'de, D: serde::Deserializer<'de>, const N: usize>(
    input: D,
) -> Result<[f32; N], D::Error> {
    Vec::<f32>::deserialize(input)?
        .try_into()
        .map_err(|_| serde::de::Error::custom(format_args!("expected exactly {N} components")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Definition {
    domain: Domain,
    version: u32,
    source: String,
    #[serde(default)]
    parameters: BTreeMap<String, Declaration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    default: Value,
    label: Option<String>,
    min: Option<f64>,
    max: Option<f64>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Parameter<'a> {
    pub name: &'a str,
    pub default: Value,
    pub label: Option<&'a str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
}

impl Value {
    fn write(self, out: &mut Vec<u8>) {
        use Value::*;
        let floats = |out: &mut Vec<u8>, tag: u8, v: &[f32]| {
            out.push(tag);
            out.extend(v.iter().flat_map(|n| n.to_le_bytes()));
        };
        match self {
            Scalar(x) => floats(out, 0, &[x]),
            Vec2(v) => floats(out, 1, &v),
            Vec3(v) => floats(out, 2, &v),
            Vec4(v) => floats(out, 3, &v),
            Color(v) => floats(out, 4, &v),
            Integer(x) => {
                out.push(5);
                out.extend(x.to_le_bytes())
            }
            Bool(x) => out.extend([6, u8::from(x)]),
            Texture2d(id) => {
                out.push(7);
                out.extend(id.to_le_bytes())
            }
        }
    }

    fn read(row: &mut &[u8]) -> ResultStr<Self> {
        fn floats<const N: usize>(row: &mut &[u8]) -> ResultStr<[f32; N]> {
            let mut v = [0.; N];
            for n in &mut v {
                *n = f32::from_bits(word(row)? as u32)
            }
            Ok(v)
        }
        Ok(match row.split_off_first() {
            Some(0) => Self::Scalar(floats::<1>(row)?[0]),
            Some(1) => Self::Vec2(floats(row)?),
            Some(2) => Self::Vec3(floats(row)?),
            Some(3) => Self::Vec4(floats(row)?),
            Some(4) => Self::Color(floats(row)?),
            Some(5) => Self::Integer(word(row)? as i32),
            Some(6) => Self::Bool(match row.split_off_first() {
                Some(0) => false,
                Some(1) => true,
                _ => return Err("invalid boolean"),
            }),
            Some(7) => Self::Texture2d(word(row)? as u32),
            _ => return Err("unknown shader parameter type"),
        })
    }
}

impl Parameter<'_> {
    pub fn check(&self, value: Value, texture: impl Fn(u32) -> bool) -> Result<(), &'static str> {
        use Value::*;
        if std::mem::discriminant(&self.default) != std::mem::discriminant(&value) {
            return Err("wrong parameter type");
        }
        let in_range = |v: f64| {
            v.is_finite() && self.min.is_none_or(|m| v >= m) && self.max.is_none_or(|m| v <= m)
        };
        let finite = |v: &f32| v.is_finite();
        if !matches!(value, Scalar(_) | Integer(_)) && (self.min.is_some() || self.max.is_some()) {
            return Err("ranges require a scalar or integer");
        }
        for n in [self.min, self.max].into_iter().flatten() {
            if !n.is_finite()
                || match value {
                    Integer(_) => f64::from(n as i32) != n,
                    _ => !(n as f32).is_finite(),
                }
            {
                return Err("invalid range endpoint");
            }
        }
        let valid = match value {
            Scalar(v) => in_range(f64::from(v)),
            Integer(v) => in_range(f64::from(v)),
            Vec2(v) => v.iter().all(finite),
            Vec3(v) => v.iter().all(finite),
            Vec4(v) => v.iter().all(finite),
            Color(v) => v.iter().all(|x| (0.0..=1.0).contains(x)),
            Bool(_) => true,
            Texture2d(id) => return texture(id).then_some(()).ok_or("missing texture2d atlas"),
        };
        valid.then_some(()).ok_or("nonfinite or out-of-range value")
    }
}

// Prepare both directories directly in the same buffer. A project can
// reference many files, each individually within the host read allowance.
fn reserve(out: &mut Vec<u8>, n: usize, limit: usize) -> Result<(), String> {
    if out.len().checked_add(n).is_none_or(|end| end > limit) {
        return Err(format!(
            "decoded shader section exceeds available budget ({limit} bytes)"
        ));
    }
    out.try_reserve(n)
        .map_err(|_| "cannot allocate shader section".into())
}

fn block(out: &mut Vec<u8>, data: &[u8], limit: usize) -> Result<(), String> {
    reserve(out, 4 + data.len(), limit)?;
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
    Ok(())
}

fn directory<T>(
    out: &mut Vec<u8>,
    items: &BTreeMap<String, T>,
    limit: usize,
    mut write: impl FnMut(&mut Vec<u8>, &T) -> Result<(), String>,
) -> Result<(), String> {
    let start = out.len();
    reserve(out, 4 + 4 * items.len(), limit)?;
    out.extend((items.len() as u32).to_le_bytes());
    out.resize(start + 4 + 4 * items.len(), 0);
    for (i, (name, item)) in items.iter().enumerate() {
        if !super::valid_id(name) {
            return Err(format!("invalid shader name {name:?}"));
        }
        let at = (out.len() - start) as u32;
        let slot = start + 4 + i * 4;
        out[slot..slot + 4].copy_from_slice(&at.to_le_bytes());
        block(out, name.as_bytes(), limit)?;
        write(out, item).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

pub(super) fn encode(
    files: &BTreeMap<String, String>,
    mut read: impl FnMut(&str) -> Result<String, String>,
    atlases: impl ExactSizeIterator<Item = u32> + Clone,
    limit: usize,
) -> Result<(Vec<u8>, usize), String> {
    let mut bytes = Vec::new();
    reserve(&mut bytes, 4 + 4 * atlases.len(), limit)?;
    bytes.extend((atlases.len() as u32).to_le_bytes());
    for id in atlases.clone() {
        bytes.extend(id.to_le_bytes())
    }
    directory(&mut bytes, files, limit, |out, path| {
        let def: Definition =
            toml_edit::de::from_str(&read(path)?).map_err(|e| format!("{path}: {e}"))?;
        reserve(out, 5, limit)?;
        out.extend(def.version.to_le_bytes());
        out.push(match def.domain {
            Domain::Surface => 0,
            Domain::Canvas => 1,
            Domain::Screen => 2,
        });
        block(out, path.as_bytes(), limit)?;
        block(out, def.source.as_bytes(), limit)?;
        directory(out, &def.parameters, limit, |out, p| {
            // Two optional f64 bounds and at most one tagged vec4. Check
            // the actual record size with the label, including empty labels.
            out.try_reserve(2 * 9 + 17)
                .map_err(|_| "cannot allocate shader parameter")?;
            for bound in [p.min, p.max] {
                out.push(u8::from(bound.is_some()));
                if let Some(n) = bound {
                    let n = if matches!(p.default, Value::Scalar(_)) {
                        f64::from(n as f32)
                    } else {
                        n
                    };
                    out.extend(n.to_le_bytes());
                }
            }
            p.default.write(out);
            let label = p.label.as_deref().unwrap_or("").as_bytes();
            reserve(out, label.len(), limit)?;
            out.extend(label);
            Ok(())
        })
    })?;
    let canvas = validate(&bytes, atlases)?;
    Ok((bytes, canvas))
}

type ResultStr<T> = Result<T, &'static str>;
fn word(bytes: &mut &[u8]) -> ResultStr<usize> {
    Ok(u32::from_le_bytes(
        bytes
            .split_off(..4)
            .ok_or("short shader word")?
            .try_into()
            .unwrap(),
    ) as usize)
}
fn text<'a>(bytes: &mut &'a [u8]) -> ResultStr<&'a str> {
    let n = word(bytes)?;
    std::str::from_utf8(bytes.split_off(..n).ok_or("short shader field")?)
        .map_err(|_| "invalid shader UTF-8")
}

#[derive(Clone, Copy)]
struct Directory<'a> {
    data: &'a [u8],
    count: usize,
}
impl<'a> Directory<'a> {
    fn read(data: &'a [u8]) -> ResultStr<Self> {
        let count = word(&mut &data[..])?;
        if count > (data.len() - 4) / 4 || (count == 0 && data.len() != 4) {
            return Err("invalid shader directory");
        }
        Ok(Self { data, count })
    }
    fn at(self, i: usize) -> usize {
        if i == self.count {
            return self.data.len();
        }
        let pos = 4 + i * 4;
        u32::from_le_bytes(self.data[pos..pos + 4].try_into().unwrap()) as usize
    }
    fn record(self, i: usize) -> ResultStr<(&'a str, &'a [u8])> {
        let start = self.at(i);
        if i == 0 && start != 4 + 4 * self.count {
            return Err("invalid shader directory start");
        }
        let mut row = self
            .data
            .get(start..self.at(i + 1))
            .ok_or("invalid shader offset")?;
        Ok((text(&mut row)?, row))
    }
    fn checked(self) -> impl Iterator<Item = ResultStr<(&'a str, &'a [u8])>> {
        let mut prev = "";
        (0..self.count).map(move |i| {
            let (name, row) = self.record(i)?;
            if !super::valid_id(name) || name <= prev {
                return Err("invalid, duplicate or unordered shader name");
            }
            prev = name;
            Ok((name, row))
        })
    }
    fn find(self, name: &str) -> Option<(usize, &'a str, &'a [u8])> {
        let (mut lo, mut hi) = (0, self.count);
        while lo < hi {
            let i = lo + (hi - lo) / 2;
            let (key, row) = self.record(i).ok()?;
            match key.cmp(name) {
                std::cmp::Ordering::Less => lo = i + 1,
                std::cmp::Ordering::Greater => hi = i,
                std::cmp::Ordering::Equal => return Some((i, key, row)),
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
pub struct Shader<'a> {
    pub id: &'a str,
    pub domain: Domain,
    pub version: usize,
    pub file: &'a str,
    pub source: &'a str,
    parameters: Directory<'a>,
    record: &'a [u8],
}

fn domain(row: &mut &[u8]) -> ResultStr<Domain> {
    match row.split_off_first() {
        Some(0) => Ok(Domain::Surface),
        Some(1) => Ok(Domain::Canvas),
        Some(2) => Ok(Domain::Screen),
        _ => Err("unknown shader domain"),
    }
}

impl<'a> Shader<'a> {
    fn read(id: &'a str, mut row: &'a [u8]) -> ResultStr<Self> {
        let record = row;
        let version = word(&mut row)?;
        let domain = domain(&mut row)?;
        let file = text(&mut row)?;
        let source = text(&mut row)?;
        Ok(Self {
            id,
            domain,
            version,
            file,
            source,
            parameters: Directory::read(row)?,
            record,
        })
    }
    pub fn parameters(self) -> impl ExactSizeIterator<Item = Parameter<'a>> {
        (0..self.parameters.count).map(move |i| {
            let (name, row) = self.parameters.record(i).unwrap();
            parameter(name, row, true).unwrap()
        })
    }
    pub fn parameter(self, name: &str) -> Option<Parameter<'a>> {
        let (_, key, row) = self.parameters.find(name)?;
        parameter(key, row, true).ok()
    }
}

fn parameter<'a>(name: &'a str, mut row: &'a [u8], reflect: bool) -> ResultStr<Parameter<'a>> {
    let mut bound = || match row.split_off_first() {
        Some(0) => Ok(None),
        Some(1) => Ok(Some(f64::from_le_bytes(
            row.split_off(..8).ok_or("short range")?.try_into().unwrap(),
        ))),
        _ => Err("invalid range flag"),
    };
    let (min, max) = (bound()?, bound()?);
    let default = Value::read(&mut row)?;
    let label = if reflect {
        std::str::from_utf8(row).map_err(|_| "invalid parameter label")?
    } else {
        ""
    };
    if label.contains('\0') {
        return Err("invalid parameter metadata");
    }
    Ok(Parameter {
        name,
        label: (!label.is_empty()).then_some(label),
        min,
        max,
        default,
    })
}

fn section(mut bytes: &[u8]) -> ResultStr<(&[u8], Directory<'_>)> {
    let n = word(&mut bytes)?
        .checked_mul(4)
        .ok_or("shader texture count overflow")?;
    let ids = bytes
        .split_off(..n)
        .ok_or("short shader texture directory")?;
    Ok((ids, Directory::read(bytes)?))
}
fn texture(ids: &[u8], id: u32) -> bool {
    ids.as_chunks::<4>()
        .0
        .binary_search_by_key(&id, |n| u32::from_le_bytes(*n))
        .is_ok()
}

// Count the Canvas slots while the directory is already open. The loader
// can then reserve their exact resident cost before allocating the table.
pub(super) fn validate(bytes: &[u8], atlases: impl Iterator<Item = u32>) -> Result<usize, String> {
    let (ids, dir) = section(bytes)?;
    if ids
        .as_chunks::<4>()
        .0
        .iter()
        .map(|n| u32::from_le_bytes(*n))
        .ne(atlases)
    {
        return Err("shader texture directory does not match atlases".into());
    }
    if dir.count == 0 {
        return Err("empty shader section".into());
    }
    let mut canvas = 0;
    for item in dir.checked() {
        let (id, row) = item?;
        let shader = Shader::read(id, row).map_err(|e| format!("{id}: {e}"))?;
        if !super::export::asset_path(shader.file, &["toml"])
            || shader.source.trim().is_empty()
            || shader.source.contains('\0')
        {
            return Err(format!("{id}: invalid shader file or empty source"));
        }
        if shader.version != 1 {
            return Err(format!(
                "{id}: unsupported shader interface version {}",
                shader.version
            ));
        }
        canvas += usize::from(shader.domain == Domain::Canvas);
        for field in shader.parameters.checked() {
            let (name, row) = field.map_err(|e| format!("{id}: {e}"))?;
            let param = parameter(name, row, true).map_err(|e| format!("{id}.{name}: {e}"))?;
            param
                .check(param.default, |v| texture(ids, v))
                .map_err(|e| format!("{id}.{name}: {e} ({:?})", param.default))?;
        }
    }
    Ok(canvas)
}

// Reuse the validated directory for the shared cartridge asset namespace.
pub(super) fn check_ids<'a>(
    bytes: &[u8],
    mut other: impl Iterator<Item = &'a str>,
) -> Result<(), String> {
    let (_, dir) = section(bytes)?;
    if let Some(id) = other.find(|id| dir.find(id).is_some()) {
        return Err(format!("shader ID {id} already used by another asset"));
    }
    Ok(())
}

// The immutable directory order is shared with the renderer at install.
// Draws retain only ordinals and copied values, never a guest reference.
pub(crate) fn draw_index(bytes: &[u8], id: &str, expected: Domain) -> ResultStr<usize> {
    let (_, dir) = section(bytes)?;
    let (index, _, mut row) = dir.find(id).ok_or("unknown shader")?;
    word(&mut row)?;
    if domain(&mut row)? != expected {
        return Err(match expected {
            Domain::Surface => "mesh materials require a Surface shader",
            Domain::Screen => "screen requires a Screen shader",
            Domain::Canvas => "sprites and text require a Canvas shader",
        });
    }
    Ok(index)
}

// Lookup never scans source or control labels during draw.
pub(crate) fn resolve<'a>(
    bytes: &'a [u8],
    id: &str,
    name: Option<&str>,
) -> ResultStr<Option<(usize, Parameter<'a>)>> {
    let (_, dir) = section(bytes)?;
    let (_, _, mut row) = dir.find(id).ok_or("unknown shader")?;
    let Some(name) = name else { return Ok(None) };
    row = row.get(5..).ok_or("short shader")?;
    for _ in 0..2 {
        let n = word(&mut row)?;
        row = row.get(n..).ok_or("short shader")?;
    }
    let (slot, key, data) = Directory::read(row)?
        .find(name)
        .ok_or("unknown shader parameter")?;
    let p = parameter(key, data, false)?;

    Ok(Some((slot, p)))
}

pub(crate) fn has_texture(bytes: &[u8], id: u32) -> bool {
    section(bytes).is_ok_and(|(ids, _)| texture(ids, id))
}
pub(super) fn lookup<'a>(bytes: &'a [u8], id: &str) -> Option<(usize, Shader<'a>)> {
    let (_, dir) = section(bytes).ok()?;
    let (ordinal, name, row) = dir.find(id)?;
    Some((ordinal, Shader::read(name, row).ok()?))
}

/// Encoded ID and body in the same sorted order as the input files.
pub(super) fn record_sizes(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    section(bytes)
        .into_iter()
        .flat_map(|(_, dir)| (0..dir.count).map(move |i| dir.at(i + 1) - dir.at(i)))
}

pub(crate) fn iter(bytes: &[u8]) -> impl Iterator<Item = Shader<'_>> {
    section(bytes).into_iter().flat_map(|(_, dir)| {
        (0..dir.count).map(move |i| {
            let (name, row) = dir.record(i).unwrap();
            Shader::read(name, row).unwrap()
        })
    })
}

#[test]
fn aggregate_shader_budget() {
    let files = BTreeMap::from([
        ("first".to_owned(), "a.toml".to_owned()),
        ("second".to_owned(), "b.toml".to_owned()),
    ]);
    let build = |limit| {
        encode(
            &files,
            |_| {
                Ok(r#"version=1
domain="surface"
source="fn pulse() {}"
[parameters]
power={default={scalar=1.0},label="Power"}"#
                    .into())
            },
            std::iter::empty(),
            limit,
        )
        .map(|(bytes, _)| bytes)
    };
    let full = build(super::budget::RESIDENT_BYTES).unwrap();
    assert_eq!(build(full.len()).unwrap(), full);
    // Compiler scratch is independent of the resident block. Reuse the
    // same grant across assets, including after a failed replacement.
    use super::budget::{Budgets, Pool};
    let measure = Budgets::new(usize::MAX);
    admit(&full, b"manifest", &measure, None).unwrap();
    let cost = measure.usage(Pool::Temporary).peak;
    assert_eq!(measure.usage(Pool::Temporary).live, 0);
    let exact = Budgets::new(cost);
    let held = exact.hold_temporary(1).unwrap();
    let issue = admit(&full, b"manifest", &exact, None).unwrap_err();
    assert_eq!(issue.phase, "workspace");
    assert_eq!(issue.coordinate_space, "module");
    assert_eq!(issue.location(), "a.toml#module");
    let json = serde_json::to_value(&issue).unwrap();
    assert!(json.get("line").is_none() && json.get("column").is_none());
    assert_eq!(exact.usage(Pool::Temporary).live, 1);
    drop(held);
    admit(&full, b"manifest", &exact, None).unwrap();
    assert_eq!(exact.usage(Pool::Temporary).live, 0);
    let error = build(full.len() - 1).unwrap_err();
    assert!(
        error.contains("second") && error.contains("power") && error.contains("budget"),
        "{error}"
    );
}
