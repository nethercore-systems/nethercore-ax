//! Only the trusted paint wrapper receives the submit closure. Its pointer
//! borrows immutable ROM bytes shared with the VM for the whole arena lifetime.
use super::super::MeshDraw;
use super::{Fault, Game, Meter, State, View, Vm, charge_draw, ffi};
use crate::cartridge::{
    Skin, Tracks,
    model::{Bindings, Materials, Model, Rest, Trs},
    scene, skin,
};
use glam::{Affine3A, Mat4};
use std::{collections::HashMap, ffi::CStr};

unsafe fn text(l: State, value: &str) {
    unsafe {
        ffi::lua_pushlstring(l, value.as_ptr().cast(), value.len());
    }
}

pub(super) unsafe fn vector(l: State, values: &[f32], frozen: bool) {
    unsafe {
        ffi::lua_createtable(l, values.len() as _, 0);
        for (i, &n) in values.iter().enumerate() {
            ffi::lua_pushnumber(l, n.into());
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        if frozen {
            ffi::lua_setreadonly(l, -1, 1);
        }
    }
}

// The hierarchy is immutable from the first Game instruction. Build it in
// bounded protected calls before initializing the game. A batch can span
// several models or end inside one. Only registry roots cross a GC boundary.
pub(super) fn prepare<'a>(
    vm: &mut Vm,
    models: impl Iterator<Item = (&'a str, Model<'a>)>,
    skins: impl Iterator<Item = Skin<'a>>,
    count: usize,
    reads: &[u8],
) -> Result<Vec<i32>, Fault> {
    const ROW: u32 = 14; // Ten TRS components, name, parent, primitive count and index.
    const BATCH: usize = (Game::BASE_WORK / ROW) as usize;
    let mut tables = vec![];
    let mut translations = HashMap::new();
    let mut rotations = HashMap::new();
    let mut scales = HashMap::new();
    // A rigid submission uses the ROM's prepared transforms and only needs
    // the private name index for overrides. Duplicate rows into the GC and
    // rollback arena only for potential ax.nodes reads. Skins always use
    // their full hierarchy for pose sampling.
    let ids: std::collections::BTreeSet<_> = reads.split(|&b| b == 0).collect();
    let rigid = models.flat_map(|(id, m)| {
        let full = reads.is_empty() || ids.contains(id.as_bytes());
        m.nodes()
            .enumerate()
            .map(move |(i, n)| (full, m.node_count, i, n.name, n.parent, n.count, n.local))
    });
    let skinned = skins.flat_map(|s| {
        s.nodes()
            .enumerate()
            .map(move |(i, (name, parent, local))| {
                (true, s.joint_count(), i, name, parent, 0, local)
            })
    });
    let mut rows = rigid.chain(skinned);
    for start in (0..count).step_by(BATCH) {
        let len = BATCH.min(count - start);
        // Grow only as the Game heap admits rows, even for an oversized ROM.
        translations
            .try_reserve(len)
            .and_then(|_| rotations.try_reserve(len))
            .and_then(|_| scales.try_reserve(len))
            .map_err(|_| "insufficient host memory for model vectors")?;
        vm.run("load", ROW * len as u32, |l| unsafe {
            ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
            for (at, (full, size, index, name, parent, parts, local)) in
                rows.by_ref().take(len).enumerate()
            {
                if index == 0 {
                    let capacity = if full { size as i32 } else { 0 };
                    ffi::lua_createtable(l, capacity, 2);
                    super::int_field(l, c"count", size as _);
                    tables.push(ffi::lua_ref(l, -1));
                    ffi::lua_createtable(l, 0, capacity);
                    ffi::lua_pushvalue(l, -1);
                    ffi::lua_rawsetfield(l, -3, c"index".as_ptr());
                } else if at == 0 {
                    ffi::lua_rawgeti(l, ffi::LUA_REGISTRYINDEX, *tables.last().unwrap() as _);
                    ffi::lua_rawgetfield(l, -1, c"index".as_ptr());
                }
                if !name.is_empty() {
                    text(l, name);
                    ffi::lua_pushvalue(l, -1);
                    let unique = ffi::lua_rawget(l, -3) == ffi::LUA_TNIL;
                    ffi::lua_pop(l, 1);
                    if unique {
                        ffi::lua_pushinteger(l, (index + 1) as _);
                    } else {
                        // Repeated artist names are accessible only by index.
                        ffi::lua_pushboolean(l, 0);
                    }
                    ffi::lua_rawset(l, -3);
                }
                if full {
                    ffi::lua_createtable(l, 0, 6);
                    text(l, name);
                    ffi::lua_rawsetfield(l, -2, c"name".as_ptr());
                    if let Some(parent) = parent {
                        super::int_field(l, c"parent", (parent + 1) as _);
                    }
                    super::int_field(l, c"primitives", parts as _);
                    let row = (*tables.last().unwrap(), (index + 1) as i32);
                    rest_field(l, c"translation", local.translation, &mut translations, row);
                    rest_field(l, c"rotation", local.rotation, &mut rotations, row);
                    rest_field(l, c"scale", local.scale, &mut scales, row);
                    ffi::lua_setreadonly(l, -1, 1);
                    ffi::lua_rawseti(l, -3, (index + 1) as _);
                }
                if index + 1 == size {
                    ffi::lua_setreadonly(l, -1, 1);
                    ffi::lua_setreadonly(l, -2, 1);
                    ffi::lua_pop(l, 2);
                }
            }
        })?;
    }
    Ok(tables)
}

// Remember the first row for each exact value (including signed zero).
// Its hierarchy is already rooted across batches, so even a unique vector
// needs no additional registry slot in the Game heap.
unsafe fn rest_field<const N: usize>(
    l: State,
    field: &CStr,
    values: [f32; N],
    sources: &mut HashMap<[u32; N], (i32, i32)>,
    row: (i32, i32),
) {
    let bits = values.map(f32::to_bits);
    unsafe {
        if let Some(&(table, index)) = sources.get(&bits) {
            ffi::lua_rawgeti(l, ffi::LUA_REGISTRYINDEX, table.into());
            ffi::lua_rawgeti(l, -1, index.into());
            ffi::lua_rawgetfield(l, -1, field.as_ptr());
            ffi::lua_rawsetfield(l, -4, field.as_ptr());
            ffi::lua_pop(l, 2);
        } else {
            vector(l, &values, true);
            ffi::lua_rawsetfield(l, -2, field.as_ptr());
            sources.insert(bits, row);
        }
    }
}

// A sorted index into the original ROM. Keep arbitrary-length track names
// out of checkpoints. A Luau byte buffer need not be aligned.
#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Label {
    start: u32,
    end: u32,
    slot: u32,
}

unsafe extern "C-unwind" fn named(l: State) -> i32 {
    unsafe {
        if ffi::lua_type(l, 1) != ffi::LUA_TSTRING {
            return 0;
        }
        let mut len = 0;
        let key = ffi::lua_tolstring(l, 1, &mut len);
        let name = std::slice::from_raw_parts(key.cast::<u8>(), len);
        let bytes = model_bytes(l);
        if ffi::lua_type(l, ffi::lua_upvalueindex(3)) == ffi::LUA_TNUMBER {
            let count = ffi::lua_tointeger(l, ffi::lua_upvalueindex(3)) as usize;
            let Some(slot) = Materials::lookup(bytes, count, name) else {
                return 0;
            };
            ffi::lua_pushinteger(l, slot as _);
            return 1;
        }
        let index = ffi::lua_tobuffer(l, ffi::lua_upvalueindex(3), &mut len);
        let labels = std::slice::from_raw_parts(index.cast::<Label>(), len / size_of::<Label>());
        let Ok(at) = labels
            .binary_search_by(|label| bytes[label.start as usize..label.end as usize].cmp(name))
        else {
            return 0;
        };
        ffi::lua_pushinteger(l, labels[at].slot as _);
        1
    }
}

unsafe fn push_bytes(l: State, bytes: &[u8]) {
    unsafe {
        ffi::lua_pushlightuserdata(l, bytes.as_ptr().cast_mut().cast());
        ffi::lua_pushinteger(l, bytes.len() as _);
    }
}

unsafe fn model_bytes<'a>(l: State) -> &'a [u8] {
    unsafe {
        // Backed by Vm::models or Vm::_skins. The pair of upvalues
        // stays private and immutable through every checkpoint and restore.
        let start = ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(1));
        let len = ffi::lua_tointeger(l, ffi::lua_upvalueindex(2)) as usize;
        std::slice::from_raw_parts(start.cast::<u8>(), len)
    }
}

// Material indices are already sorted by the exporter. Both maps stay
// in the pinned model directory, outside the rollback arena.
pub(super) unsafe fn push_materials(l: State, m: Model<'_>) {
    unsafe {
        push_bytes(l, m.materials.names);
        ffi::lua_pushinteger(l, m.materials.count as _);
        ffi::lua_pushcclosure(l, named, 3);
        ffi::lua_rawsetfield(l, -2, c"material_name".as_ptr());
    }
}

// Scope slot maps to this asset. Only the frozen hierarchy is handed to Game.
unsafe fn push_catalog(
    l: State,
    names: &[u8],
    bindings: &Bindings<'_>,
    ids: &[String],
    hierarchy: i32,
) {
    unsafe {
        ffi::lua_createtable(l, 0, 4);
        ffi::lua_rawgeti(l, ffi::LUA_REGISTRYINDEX, hierarchy as _);
        ffi::lua_unref(l, hierarchy);
        ffi::lua_rawsetfield(l, -2, c"nodes".as_ptr());
        ffi::lua_createtable(l, 0, (bindings.keys.len() + ids.len()) as _);
        for (i, key) in bindings
            .keys
            .iter()
            .enumerate()
            .chain(ids.iter().enumerate())
        {
            text(l, key);
            ffi::lua_pushinteger(l, (i + 1) as _);
            ffi::lua_rawset(l, -3);
        }
        ffi::lua_rawsetfield(l, -2, c"clips".as_ptr());
        if !bindings.named.is_empty() {
            push_bytes(l, names);
            let buf =
                ffi::lua_newbuffer(l, bindings.named.len() * size_of::<Label>()).cast::<Label>();
            // The binding pass already sorted these names. Each is a slice
            // of this asset's immutable clip directory.
            for (i, (&name, &slot)) in bindings.named.iter().enumerate() {
                let start = name.as_ptr().addr() - names.as_ptr().addr();
                buf.add(i).write(Label {
                    start: start as u32,
                    end: (start + name.len()) as u32,
                    slot,
                });
            }
            ffi::lua_pushcclosure(l, named, 3);
            ffi::lua_rawsetfield(l, -2, c"named".as_ptr());
        }
    }
}

// Both private closures keep this pointer in upvalue 5. Vm::_animations
// pins the immutable directory across guest collection and rollback.
unsafe fn push_tracks(l: State, tracks: Option<&Tracks>) {
    unsafe {
        if let Some(index) = tracks {
            ffi::lua_pushlightuserdata(l, std::ptr::from_ref(index).cast_mut().cast());
        } else {
            ffi::lua_pushnil(l);
        }
    }
}

unsafe fn tracks<'a>(l: State) -> Option<&'a Tracks> {
    unsafe {
        ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(5))
            .cast::<Tracks>()
            .as_ref()
    }
}

pub(super) unsafe fn push_skin(
    l: State,
    s: Skin<'_>,
    bindings: &Bindings<'_>,
    ids: &[String],
    hierarchy: i32,
) {
    unsafe {
        push_catalog(l, s.names, bindings, ids, hierarchy);
        push_bytes(l, s.joints);
        ffi::lua_pushinteger(l, s.joint_count() as _);
        ffi::lua_pushinteger(l, s.clip_count() as _);
        push_tracks(l, s.tracks);
        ffi::lua_pushcclosure(l, pose, 5);
        ffi::lua_rawsetfield(l, -2, c"pose".as_ptr());
    }
}

pub(super) unsafe fn push(
    l: State,
    m: Model<'_>,
    rest: &[Rest],
    start: usize,
    bindings: &Bindings<'_>,
    hierarchy: i32,
    tracks: Option<&Tracks>,
) {
    unsafe {
        push_catalog(l, m.clip_bytes, bindings, &[], hierarchy);
        // Keep the admitted node range. Locating it from the record header
        // would rescan all animation labels on every draw, even at rest.
        let rest = &rest[start..start + m.node_count];
        // Size both pose tables from the admitted model. The name hash
        // needs no slots for anonymous placements.
        let (mut instances, mut names, mut parents) = (0u64, 0, 0);
        for node in rest {
            instances += u64::from(node.count);
            names += i32::from(!node.name(m.node_bytes).is_empty());
            if let Some(i) = node.parent() {
                parents = parents.max(i + 1);
            }
        }
        let work = View::rest_work(rest.len(), instances, false).min(i32::MAX as u64);
        ffi::lua_createtable(l, 0, 5);
        super::int_field(l, c"start", start as _);
        super::int_field(l, c"nodes", rest.len() as _);
        super::int_field(l, c"parents", parents as _);
        super::int_field(l, c"parts", instances.min(i32::MAX as u64) as _);
        super::int_field(l, c"work", work as _);
        ffi::lua_setreadonly(l, -1, 1);
        ffi::lua_rawsetfield(l, -2, c"rest".as_ptr());

        push_bytes(l, m.node_bytes);
        ffi::lua_pushlightuserdata(l, rest.as_ptr().cast_mut().cast());
        ffi::lua_pushinteger(l, rest.len() as _);
        push_tracks(l, tracks);
        ffi::lua_pushinteger(l, names.into());
        ffi::lua_pushcclosure(l, submit, 6);
        ffi::lua_rawsetfield(l, -2, c"submit".as_ptr());
    }
}

pub(super) unsafe fn read_floats<const N: usize>(l: State, index: i32) -> [f32; N] {
    unsafe {
        std::array::from_fn(|i| {
            ffi::lua_rawgeti(l, index, (i + 1) as _);
            ffi::luaL_checktype(l, -1, ffi::LUA_TNUMBER);
            let v = ffi::lua_tonumber(l, -1);
            if !(-f64::from(f32::MAX)..=f64::from(f32::MAX)).contains(&v) {
                ffi::luaL_error(l, c"expected a finite transform".as_ptr());
            }
            ffi::lua_pop(l, 1);
            v as f32
        })
    }
}

// A placement is first a pending local edit, then a world matrix. The
// parent-first pass reads each edit exactly once before replacing that row.
// Both layouts contain only integers and floats and use unaligned access.
#[derive(Clone, Copy)]
struct Edit {
    paths: u32,
    local: Trs,
}

unsafe fn animate(
    l: State,
    row: usize,
    source: &[u8],
    rest: &[Rest],
    parts: *mut Instance,
) -> Result<(), &'static str> {
    const { assert!(size_of::<Edit>() <= size_of::<Instance>()) };
    unsafe {
        let Some(tracks) = tracks(l) else {
            return Ok(());
        };
        // Only the trusted wrapper supplies this table. It has one numeric
        // entry per enabled clip. The clock and its channels are paid once.
        ffi::lua_pushnil(l);
        while ffi::lua_next(l, 3) != 0 {
            let index = ffi::lua_tointeger(l, -2) as usize - 1;
            let seconds = ffi::lua_tonumber(l, -1);
            ffi::lua_pop(l, 1);
            let channels = tracks.clip(index);
            charge(
                l,
                super::DrawCall::Model,
                row,
                1 + channels.len() as u32 * View::MODEL_CHANNEL,
            );
            for channel in channels {
                let i = channel.target as usize;
                let at = parts.add(i).cast::<Edit>();
                let mut edit = at.read_unaligned();
                if edit.paths == 0 {
                    edit.local = rest[i].node(source).local;
                }
                edit.local
                    .animate(&source[channel.offset as usize..], seconds, &mut edit.paths)?;
                at.write_unaligned(edit);
            }
        }
        Ok(())
    }
}

unsafe fn override_vector<const N: usize>(l: State, slot: i32) -> Option<[f32; N]> {
    unsafe {
        let present = ffi::lua_rawgeti(l, -1, slot.into()) != ffi::LUA_TNIL;
        let value = present.then(|| read_floats(l, -1));
        ffi::lua_pop(l, 1);
        value
    }
}

unsafe fn charge(l: State, call: super::DrawCall, row: usize, cost: u32) {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        charge_draw(l, meter, call, row as _, cost);
    }
}

// Only the trusted draw wrapper owns this closure and the output buffer.
// Arguments: frozen hierarchy, world (nil to sample), clip slot, seconds,
// optional complete local pose, next recording row. No VM handle leaves draw.
unsafe extern "C-unwind" fn pose(l: State) -> i32 {
    unsafe {
        match build_pose(l) {
            Ok(results) => results,
            Err(detail) => {
                text(l, detail);
                ffi::lua_error(l)
            }
        }
    }
}

unsafe fn component<const N: usize>(l: State, key: &std::ffi::CStr) -> [f32; N] {
    unsafe {
        ffi::lua_rawgetfield(l, -1, key.as_ptr());
        ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
        if ffi::lua_objlen(l, -1) != N {
            ffi::luaL_error(l, c"expected local XYZ or XYZW".as_ptr());
        }
        let value = read_floats(l, -1);
        ffi::lua_pop(l, 1);
        value
    }
}

unsafe fn build_pose(l: State) -> Result<i32, &'static str> {
    unsafe {
        let count = ffi::lua_tointeger(l, ffi::lua_upvalueindex(3)) as usize;
        let clips = ffi::lua_tointeger(l, ffi::lua_upvalueindex(4)) as usize;
        let row = ffi::lua_tointeger(l, 6) as usize;
        let custom = ffi::lua_isnil(l, 5) == 0;
        let sample = ffi::lua_isnil(l, 2) != 0;
        let call = if sample {
            super::DrawCall::SamplePose
        } else {
            super::DrawCall::Model
        };
        let selected = (ffi::lua_tointeger(l, 3) as usize).saturating_sub(1);
        let seconds = (ffi::lua_isnil(l, 4) == 0).then(|| ffi::lua_tonumber(l, 4) as f32);
        let clock = seconds.filter(|_| !custom).map(|t| (selected, t));
        let mut rows = skin::JointRows::new(model_bytes(l), clips, tracks(l), clock);
        charge(
            l,
            call,
            row,
            View::pose_work(count, clock.is_some(), rows.channels()),
        );
        let root = if sample {
            None
        } else {
            let world = read_floats(l, 2);
            if !scene::valid_world(&world) {
                return Err("invalid or singular model transform");
            }
            Some(Affine3A::from_cols_array(&world))
        };
        let matrices =
            root.map(|_| ffi::lua_newbuffer(l, count * size_of::<[f32; 16]>()).cast::<[f32; 16]>());
        ffi::lua_createtable(l, count as _, if sample { 0 } else { count as _ });
        for i in 0..count {
            let (parent, local) = if custom {
                ffi::lua_rawgeti(l, 1, (i + 1) as _);
                ffi::lua_rawgetfield(l, -1, c"parent".as_ptr());
                let parent = (ffi::lua_tointeger(l, -1) as usize).checked_sub(1);
                ffi::lua_pop(l, 2);
                ffi::lua_rawgeti(l, 5, (i + 1) as _);
                ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
                let local = Trs {
                    translation: component(l, c"translation"),
                    rotation: component(l, c"rotation"),
                    scale: component(l, c"scale"),
                };
                ffi::lua_pop(l, 1);
                if (glam::Quat::from_array(local.rotation).length() - 1.).abs() > 1e-5 {
                    return Err("expected a unit joint rotation");
                }
                (parent, local)
            } else {
                rows.read(i, None)?
            };
            if let Some((root, matrices)) = root.zip(matrices) {
                // The parent comes only from the admitted hierarchy. Every
                // parent precedes this child. The buffer stays rooted at 7.
                if parent.is_some_and(|p| p >= i) {
                    return Err("invalid joint parent");
                }
                let joint = skin::compose(parent.map(|p| matrices.add(p).read_unaligned()), local)?;
                matrices.add(i).write_unaligned(joint);
                let world = root * Affine3A::from_mat4(Mat4::from_cols_array(&joint));
                if !world.is_finite() {
                    return Err("joint world transform overflow");
                }
                vector(l, &world.to_cols_array(), true);
            } else {
                ffi::lua_createtable(l, 0, 3);
                // Sampled poses are editable, even when two joints agree.
                vector(l, &local.translation, false);
                ffi::lua_rawsetfield(l, -2, c"translation".as_ptr());
                vector(l, &local.rotation, false);
                ffi::lua_rawsetfield(l, -2, c"rotation".as_ptr());
                vector(l, &local.scale, false);
                ffi::lua_rawsetfield(l, -2, c"scale".as_ptr());
            }
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        Ok(if sample { 1 } else { 2 })
    }
}

// All variable-size scratch, including parent worlds, lives in the metered
// Luau arena. No native owner or mutable pose can escape a failed draw.
unsafe extern "C-unwind" fn submit(l: State) -> i32 {
    unsafe {
        if let Err(detail) = expand(l) {
            text(l, detail);
            ffi::lua_error(l);
        }
        1
    }
}

// The draw wrapper owns one private Luau buffer per ax.model pose.
// It doubles as parent scratch and the ordered list of primitive ranges.
// All fields accept any bit pattern. Buffer alignment is immaterial.
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance {
    world: [f32; 12],
    first: u32,
    count: u32,
    hidden: u16,
    no_cast: u16,
}

#[repr(C, packed)]
pub(super) struct Parent([f32; 12]);

impl Instance {
    fn place(
        node: &Rest,
        parent: Affine3A,
        local: Affine3A,
        hidden: bool,
        no_cast: bool,
    ) -> Result<Self, &'static str> {
        let world = (parent * local).to_cols_array();
        if !scene::valid_world(&world) {
            return Err("invalid or singular model transform");
        }
        Ok(Self {
            world,
            first: node.first,
            count: if hidden { 0 } else { node.count },
            hidden: hidden.into(),
            no_cast: no_cast.into(),
        })
    }
}

unsafe fn emit(
    l: State,
    mut draw: MeshDraw,
    part: Instance,
    out: &mut Vec<MeshDraw>,
    total: usize,
) {
    if part.count as usize > total - out.len() {
        unsafe { ffi::lua_error(l) };
    }
    if part.no_cast != 0 {
        draw.surface.flags |= MeshDraw::NO_CAST;
    }
    draw.offset.copy_from_slice(&part.world[9..]);
    draw.basis.copy_from_slice(&part.world[..9]);
    for index in 0..part.count {
        draw.asset = part.first as usize + index as usize;
        out.push(draw);
    }
}

// Expand a rigid ax.mesh directly into the final recording.
pub(super) unsafe fn append_rest(
    l: State,
    draw: MeshDraw,
    rest: &[Rest],
    scratch: &mut [Parent],
    out: &mut Vec<MeshDraw>,
    total: usize,
) {
    unsafe {
        let get = |key: &std::ffi::CStr| {
            ffi::lua_rawgetfield(l, -1, key.as_ptr());
            let n = ffi::lua_tointeger(l, -1) as usize;
            ffi::lua_pop(l, 1);
            n
        };
        let start = get(c"start");
        let nodes = &rest[start..start + get(c"nodes")];
        let parents = &mut scratch[..get(c"parents")];
        let root = Affine3A::from_mat3_translation(
            glam::Mat3::from_cols_array(&draw.basis),
            draw.offset.into(),
        );
        for (i, node) in nodes.iter().enumerate() {
            // Every parent precedes its child, including empty sockets.
            let parent = node.parent().map_or(root, |p| {
                let world = parents[p].0;
                Affine3A::from_cols_array(&world)
            });
            let local = Affine3A::from_cols_array(&node.local);
            let part = match Instance::place(node, parent, local, false, false) {
                Ok(part) => part,
                Err(detail) => {
                    text(l, detail);
                    ffi::lua_error(l)
                }
            };
            if i < parents.len() {
                parents[i] = Parent(part.world);
            }
            emit(l, draw, part, out, total);
        }
    }
}

pub(super) unsafe fn append(l: State, draw: MeshDraw, out: &mut Vec<MeshDraw>, total: usize) {
    unsafe {
        let mut bytes = 0;
        let p = ffi::lua_tobuffer(l, -1, &mut bytes).cast::<Instance>();
        if p.is_null() || !bytes.is_multiple_of(size_of::<Instance>()) {
            ffi::lua_error(l);
        }
        for i in 0..bytes / size_of::<Instance>() {
            emit(l, draw, p.add(i).read_unaligned(), out, total);
        }
    }
}

// Arguments are the existing private mesh list, the root affine, numeric
// clip clocks, numeric node overrides, an optional material row and the
// root shadow and visibility controls, independent of material work.
unsafe fn expand(l: State) -> Result<(), &'static str> {
    unsafe {
        // The validated slice and its charge are pinned by Vm::models
        // across every arena restore, just like the original node bytes.
        let rest = ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(3)).cast::<Rest>();
        let node_count = ffi::lua_tointeger(l, ffi::lua_upvalueindex(4)) as usize;
        let rest = std::slice::from_raw_parts(rest, node_count);
        let world = read_floats(l, 2);
        if !scene::valid_world(&world) {
            return Err("invalid or singular model transform");
        }
        let root = Affine3A::from_cols_array(&world);
        ffi::lua_rawgeti(l, 1, 0);
        let before = ffi::lua_tointeger(l, -1) as usize;
        ffi::lua_pop(l, 1);
        let mut row = before;
        let clocks = ffi::lua_isnil(l, 3) == 0;
        let controls = ffi::lua_isnil(l, 4) == 0;
        let root_no_cast = ffi::lua_toboolean(l, 6) != 0;
        let root_hidden = ffi::lua_toboolean(l, 7) != 0;
        ffi::lua_pop(l, 2);
        // Cover every parent composition and returned matrix up front.
        // The number of visible primitives depends on inherited visibility.
        let base = View::rest_work(node_count, 0, true);
        charge(
            l,
            super::DrawCall::Model,
            row + 1,
            base.min(u32::MAX as u64) as u32,
        );
        // Slot 6 stays rooted through sampling and publication.
        let parts = ffi::lua_newbuffer(l, node_count * size_of::<Instance>()).cast::<Instance>();
        let source = model_bytes(l);
        if clocks {
            parts.write_bytes(0, node_count);
            animate(l, row + 1, source, rest, parts)?;
        }
        let names = ffi::lua_tointeger(l, ffi::lua_upvalueindex(6));
        ffi::lua_createtable(l, node_count as _, names as _); // 7: poses
        for (index, node) in rest.iter().enumerate() {
            let (parent, mut hidden, mut no_cast) = if let Some(i) = node.parent() {
                let parent = parts.add(i).read_unaligned();
                (
                    Affine3A::from_cols_array(&parent.world),
                    parent.hidden != 0,
                    parent.no_cast != 0,
                )
            } else {
                (root, root_hidden, root_no_cast)
            };
            // Animation targets and controls require names. Reuse the
            // prepared local matrix of every untouched placement. Always
            // compose with this instance's (possibly edited) parent.
            let name = node.name(source);
            let mut edit = None;
            if !name.is_empty() {
                if clocks {
                    let active = parts.add(index).cast::<Edit>().read_unaligned();
                    edit = (active.paths != 0).then_some(active.local);
                }
                if controls {
                    if ffi::lua_rawgeti(l, 4, (index + 1) as _) != ffi::LUA_TNIL {
                        let translation = override_vector(l, 1);
                        let rotation = override_vector(l, 2);
                        let scale = override_vector(l, 3);
                        if translation.is_some() || rotation.is_some() || scale.is_some() {
                            let local = edit.get_or_insert_with(|| node.node(source).local);
                            local.translation = translation.unwrap_or(local.translation);
                            local.rotation = rotation.unwrap_or(local.rotation);
                            local.scale = scale.unwrap_or(local.scale);
                        }
                        ffi::lua_rawgeti(l, -1, 4);
                        hidden |= ffi::lua_toboolean(l, -1) != 0;
                        ffi::lua_pop(l, 1);
                        ffi::lua_rawgeti(l, -1, 5);
                        no_cast |= ffi::lua_toboolean(l, -1) != 0;
                        ffi::lua_pop(l, 1);
                    }
                    ffi::lua_pop(l, 1);
                }
            }
            let local = if let Some(edit) = edit {
                charge(l, super::DrawCall::Model, row + 1, View::MODEL_EDIT);
                edit.matrix()?
            } else {
                Affine3A::from_cols_array(&node.local)
            };
            let part = Instance::place(node, parent, local, hidden, no_cast)?;
            row += part.count as usize;
            parts.add(index).write_unaligned(part);
            vector(l, &part.world, true);
            if !name.is_empty() {
                text(l, name);
                ffi::lua_pushvalue(l, -2);
                ffi::lua_rawset(l, 7);
            }
            ffi::lua_rawseti(l, 7, (index + 1) as _);
        }
        if row != before {
            // The list still contains only compact ranges. Pay for all
            // additional instances before publishing them for expansion.
            let extra = View::rest_work(node_count, (row - before) as u64, true) - base;
            if extra != 0 {
                charge(
                    l,
                    super::DrawCall::Model,
                    before + 1,
                    extra.min(u32::MAX as u64) as u32,
                );
            }
            ffi::lua_pushvalue(l, 6);
            if ffi::lua_isnil(l, 5) == 0 {
                ffi::lua_rawsetfield(l, 5, c"parts".as_ptr());
                ffi::lua_pushvalue(l, 5);
            }
            ffi::lua_rawseti(l, 1, (ffi::lua_objlen(l, 1) + 1) as _);
            ffi::lua_pushinteger(l, row as _);
            ffi::lua_rawseti(l, 1, 0);
        }
        ffi::lua_setreadonly(l, 7, 1);
        Ok(())
    }
}
