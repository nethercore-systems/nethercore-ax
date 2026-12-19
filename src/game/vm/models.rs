//! Only the trusted paint wrapper receives the submit closure. Its pointer
//! borrows immutable ROM bytes shared with the VM for the whole arena lifetime.
use super::super::MeshDraw;
use super::{Fault, Game, Meter, State, View, Vm, charge_draw, ffi};
use crate::cartridge::{
    model::{Bindings, Model, Node},
    scene,
};
use glam::Affine3A;

unsafe fn text(l: State, value: &str) {
    unsafe {
        ffi::lua_pushlstring(l, value.as_ptr().cast(), value.len());
    }
}

unsafe fn vector(l: State, values: &[f32]) {
    unsafe {
        ffi::lua_createtable(l, values.len() as _, 0);
        for (i, &n) in values.iter().enumerate() {
            ffi::lua_pushnumber(l, n.into());
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        ffi::lua_setreadonly(l, -1, 1);
    }
}

// The hierarchy is immutable from the first Game instruction. Build it in
// bounded protected calls before initializing the game. A batch can span
// several models or end inside one. Only registry roots cross a GC boundary.
pub(super) fn prepare<'a>(
    vm: &mut Vm,
    models: impl Iterator<Item = Model<'a>>,
    count: usize,
) -> Result<Vec<i32>, Fault> {
    const ROW: u32 = 14; // Ten TRS components, name, parent, primitive count and index.
    const BATCH: usize = (Game::WORK_PER_CALL / ROW) as usize;
    let mut tables = vec![];
    let mut rows = models.flat_map(|m| {
        m.nodes()
            .enumerate()
            .map(move |(i, node)| (m.node_count, i, node))
    });
    for start in (0..count).step_by(BATCH) {
        let len = BATCH.min(count - start);
        vm.run("load", ROW * len as u32, |l| unsafe {
            ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
            for (at, (size, index, node)) in rows.by_ref().take(len).enumerate() {
                if index == 0 {
                    ffi::lua_createtable(l, size as _, 2);
                    super::int_field(l, c"count", size as _);
                    tables.push(ffi::lua_ref(l, -1));
                    ffi::lua_createtable(l, 0, size as _);
                    ffi::lua_pushvalue(l, -1);
                    ffi::lua_rawsetfield(l, -3, c"index".as_ptr());
                } else if at == 0 {
                    ffi::lua_rawgeti(l, ffi::LUA_REGISTRYINDEX, *tables.last().unwrap() as _);
                    ffi::lua_rawgetfield(l, -1, c"index".as_ptr());
                }
                if !node.name.is_empty() {
                    text(l, node.name);
                    ffi::lua_pushinteger(l, (index + 1) as _);
                    ffi::lua_rawset(l, -3);
                }
                push_node(l, node);
                ffi::lua_rawseti(l, -3, (index + 1) as _);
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

unsafe fn push_node(l: State, node: Node<'_>) {
    unsafe {
        ffi::lua_createtable(l, 0, 6);
        text(l, node.name);
        ffi::lua_rawsetfield(l, -2, c"name".as_ptr());
        if let Some(parent) = node.parent {
            super::int_field(l, c"parent", (parent + 1) as _);
        }
        super::int_field(l, c"primitives", node.count as _);
        vector(l, &node.local.translation);
        ffi::lua_rawsetfield(l, -2, c"translation".as_ptr());
        vector(l, &node.local.rotation);
        ffi::lua_rawsetfield(l, -2, c"rotation".as_ptr());
        vector(l, &node.local.scale);
        ffi::lua_rawsetfield(l, -2, c"scale".as_ptr());
        ffi::lua_setreadonly(l, -1, 1);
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
        // Constructed only by push, from Vm::_models. The pair of upvalues
        // stays private and immutable through every checkpoint and restore.
        let start = ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(1));
        let len = ffi::lua_tointeger(l, ffi::lua_upvalueindex(2)) as usize;
        std::slice::from_raw_parts(start.cast::<u8>(), len)
    }
}

// Scope slot maps to this asset. Only the frozen hierarchy is handed to Game.
pub(super) unsafe fn push(l: State, m: Model<'_>, bindings: &Bindings<'_>, hierarchy: i32) {
    unsafe {
        ffi::lua_createtable(l, 0, 4);
        ffi::lua_rawgeti(l, ffi::LUA_REGISTRYINDEX, hierarchy as _);
        ffi::lua_unref(l, hierarchy);
        ffi::lua_rawsetfield(l, -2, c"nodes".as_ptr());
        ffi::lua_createtable(l, 0, bindings.keys.len() as _);
        for (i, key) in bindings.keys.iter().enumerate() {
            text(l, key);
            ffi::lua_pushinteger(l, (i + 1) as _);
            ffi::lua_rawset(l, -3);
        }
        ffi::lua_rawsetfield(l, -2, c"clips".as_ptr());
        if !bindings.named.is_empty() {
            push_bytes(l, m.clip_bytes);
            let buf =
                ffi::lua_newbuffer(l, bindings.named.len() * size_of::<Label>()).cast::<Label>();
            // The binding pass already sorted these names. Each is a slice
            // of this model's length-prefixed u32 record.
            for (i, (&name, &slot)) in bindings.named.iter().enumerate() {
                let start = name.as_ptr().addr() - m.clip_bytes.as_ptr().addr();
                buf.add(i).write(Label {
                    start: start as u32,
                    end: (start + name.len()) as u32,
                    slot,
                });
            }
            ffi::lua_pushcclosure(l, named, 3);
            ffi::lua_rawsetfield(l, -2, c"named".as_ptr());
        }
        // Keep the admitted node range. Locating it from the record header
        // would rescan all animation labels on every draw, even at rest.
        push_bytes(l, m.node_bytes);
        for n in [m.first, m.node_count, m.clip_count] {
            ffi::lua_pushinteger(l, n as _);
        }
        ffi::lua_pushcclosure(l, submit, 5);
        ffi::lua_rawsetfield(l, -2, c"submit".as_ptr());
    }
}

pub(super) unsafe fn read_transform<const N: usize>(l: State, index: i32) -> [f32; N] {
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

// Read the clock for each clip once. A single NLA track can drive hundreds
// of channels. Slot 3 roots this scratch in the Game heap until submit
// returns. Only finite times pass the wrapper, so NaN means inactive.
unsafe fn clip_times(l: State, count: usize) -> Option<*const f64> {
    unsafe {
        if count == 0 {
            return None;
        }
        let times = ffi::lua_newbuffer(l, count * size_of::<f64>()).cast::<f64>();
        for i in 0..count {
            let time = if ffi::lua_rawgeti(l, 3, (i + 1) as _) == ffi::LUA_TNIL {
                f64::NAN
            } else {
                ffi::lua_tonumber(l, -1)
            };
            ffi::lua_pop(l, 1);
            times.add(i).write_unaligned(time);
        }
        ffi::lua_replace(l, 3);
        Some(times)
    }
}

unsafe fn override_vector<const N: usize>(l: State, slot: i32, dest: &mut [f32; N]) {
    unsafe {
        if ffi::lua_rawgeti(l, -1, slot.into()) != ffi::LUA_TNIL {
            *dest = read_transform(l, -1);
        }
        ffi::lua_pop(l, 1);
    }
}

unsafe fn charge(l: State, row: usize, cost: u32) {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        charge_draw(l, meter, "model", row as _, cost);
    }
}

// All variable-size scratch, including parent worlds, lives in the metered
// Luau arena. No native owner or mutable pose can escape a failed draw.
unsafe extern "C-unwind" fn submit(l: State) -> i32 {
    unsafe {
        let publish = ffi::lua_toboolean(l, 6) != 0;
        ffi::lua_pop(l, 1);
        if let Err(detail) = expand(l, publish) {
            text(l, detail);
            ffi::lua_error(l);
        }
        i32::from(publish)
    }
}

// The draw wrapper owns one private Luau buffer per submitted model.
// It doubles as parent scratch and the ordered list of primitive ranges.
// All fields accept any bit pattern. Buffer alignment is immaterial.
#[repr(C)]
#[derive(Clone, Copy)]
struct Instance {
    world: [f32; 12],
    first: u32,
    count: u32,
    hidden: u32,
}

pub(super) unsafe fn append(l: State, mut draw: MeshDraw, out: &mut Vec<MeshDraw>, total: usize) {
    unsafe {
        let mut bytes = 0;
        let p = ffi::lua_tobuffer(l, -1, &mut bytes).cast::<Instance>();
        if p.is_null() || !bytes.is_multiple_of(size_of::<Instance>()) {
            ffi::lua_error(l);
        }
        for i in 0..bytes / size_of::<Instance>() {
            let part = p.add(i).read_unaligned();
            if part.count as usize > total - out.len() {
                ffi::lua_error(l);
            }
            draw.offset.copy_from_slice(&part.world[9..]);
            draw.basis.copy_from_slice(&part.world[..9]);
            for index in 0..part.count {
                draw.asset = part.first as usize + index as usize;
                out.push(draw);
            }
        }
    }
}

// Arguments are the existing private mesh list, the root affine, numeric
// clip clocks, numeric node overrides and an optional material row.
unsafe fn expand(l: State, publish: bool) -> Result<(), &'static str> {
    unsafe {
        let [first, node_count, clip_count] =
            [3, 4, 5].map(|i| ffi::lua_tointeger(l, ffi::lua_upvalueindex(i)) as usize);
        let root = Affine3A::from_cols_array(&read_transform(l, 2));
        ffi::lua_rawgeti(l, 1, 0);
        let before = ffi::lua_tointeger(l, -1) as usize;
        ffi::lua_pop(l, 1);
        let mut row = before;
        let clocks = if ffi::lua_isnil(l, 3) == 0 {
            clip_count
        } else {
            0
        };
        charge(l, row + 1, View::model_work(node_count, publish, clocks));
        let times = clip_times(l, clocks);
        let controls = ffi::lua_isnil(l, 4) == 0;
        // Slot 6 is rooted until the batch is installed. Luau does not
        // move buffers and admission requires each parent to precede its child.
        let parts = ffi::lua_newbuffer(l, node_count * size_of::<Instance>()).cast::<Instance>();
        if publish {
            ffi::lua_createtable(l, node_count as _, node_count as _); // 7: poses
        }
        for (index, node) in Node::iter(model_bytes(l), node_count).enumerate() {
            let (parent, mut hidden) = if let Some(i) = node.parent {
                let parent = parts.add(i).read_unaligned();
                (Affine3A::from_cols_array(&parent.world), parent.hidden != 0)
            } else {
                (root, false)
            };
            let mut local = if let Some(times) = times {
                node.sample(|i| {
                    charge(l, row + 1, View::MODEL_CHANNEL);
                    // Model admission checks every channel's clip index.
                    let t = times.add(i).read_unaligned();
                    Ok(t.is_finite().then_some(t))
                })?
            } else {
                node.local
            };
            if controls {
                if ffi::lua_rawgeti(l, 4, (index + 1) as _) != ffi::LUA_TNIL {
                    override_vector(l, 1, &mut local.translation);
                    override_vector(l, 2, &mut local.rotation);
                    override_vector(l, 3, &mut local.scale);
                    ffi::lua_rawgeti(l, -1, 4);
                    hidden |= ffi::lua_toboolean(l, -1) != 0;
                    ffi::lua_pop(l, 1);
                }
                ffi::lua_pop(l, 1);
            }
            let world = (parent * local.matrix()?).to_cols_array();
            if !scene::valid_world(&world) {
                return Err("invalid or singular model transform");
            }
            let count = if hidden { 0 } else { node.count as u32 };
            if count != 0 {
                charge(l, row + 1, count * View::MODEL_PART);
                row += count as usize;
            }
            parts.add(index).write_unaligned(Instance {
                world,
                first: (first + node.first) as u32,
                count,
                hidden: hidden.into(),
            });
            if publish {
                vector(l, &world);
                if !node.name.is_empty() {
                    text(l, node.name);
                    ffi::lua_pushvalue(l, -2);
                    ffi::lua_rawset(l, 7);
                }
                ffi::lua_rawseti(l, 7, (index + 1) as _);
            }
        }
        if row != before {
            ffi::lua_pushvalue(l, 6);
            if ffi::lua_isnil(l, 5) == 0 {
                ffi::lua_rawseti(l, 5, 0);
                ffi::lua_pushvalue(l, 5);
            }
            ffi::lua_rawseti(l, 1, (ffi::lua_objlen(l, 1) + 1) as _);
            ffi::lua_pushinteger(l, row as _);
            ffi::lua_rawseti(l, 1, 0);
        }
        if publish {
            ffi::lua_setreadonly(l, 7, 1);
        }
        Ok(())
    }
}
