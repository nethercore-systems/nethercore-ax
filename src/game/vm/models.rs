//! Only the trusted paint wrapper receives the submit closure. Its pointer
//! borrows immutable ROM bytes shared with the VM for the whole arena lifetime.
use super::{Meter, State, View, diagnostic, ffi};
use crate::cartridge::{model::Model, scene};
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

// Scope slot maps to this asset. Only the frozen hierarchy is handed to Game.
pub(super) unsafe fn push(l: State, m: Model<'_>, keys: &[String]) {
    unsafe {
        ffi::lua_createtable(l, 0, 3);
        ffi::lua_createtable(l, m.node_count as _, 2);
        super::int_field(l, c"count", m.node_count as _);
        ffi::lua_createtable(l, 0, m.node_count as _);
        for (index, node) in m.nodes().enumerate() {
            if !node.name.is_empty() {
                text(l, node.name);
                ffi::lua_pushinteger(l, (index + 1) as _);
                ffi::lua_rawset(l, -3);
            }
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
            ffi::lua_rawseti(l, -3, (index + 1) as _);
        }
        ffi::lua_setreadonly(l, -1, 1);
        ffi::lua_rawsetfield(l, -2, c"index".as_ptr());
        ffi::lua_setreadonly(l, -1, 1);
        ffi::lua_rawsetfield(l, -2, c"nodes".as_ptr());
        ffi::lua_createtable(l, 0, keys.len() as _);
        for (i, key) in keys.iter().enumerate() {
            text(l, key);
            ffi::lua_pushinteger(l, (i + 1) as _);
            ffi::lua_rawset(l, -3);
        }
        ffi::lua_rawsetfield(l, -2, c"clips".as_ptr());
        ffi::lua_pushlightuserdata(l, m.bytes.as_ptr().cast_mut().cast());
        ffi::lua_pushinteger(l, m.bytes.len() as _);
        ffi::lua_pushcclosure(l, submit, 2);
        ffi::lua_rawsetfield(l, -2, c"submit".as_ptr());
    }
}

unsafe fn read<const N: usize>(l: State, index: i32) -> [f32; N] {
    unsafe {
        std::array::from_fn(|i| {
            ffi::lua_rawgeti(l, index, (i + 1) as _);
            let v = ffi::lua_tonumber(l, -1) as f32;
            ffi::lua_pop(l, 1);
            v
        })
    }
}

unsafe fn override_vector<const N: usize>(l: State, slot: i32, dest: &mut [f32; N]) {
    unsafe {
        if ffi::lua_rawgeti(l, -1, slot.into()) != ffi::LUA_TNIL {
            *dest = read(l, -1);
        }
        ffi::lua_pop(l, 1);
    }
}

unsafe fn charge(l: State, row: usize, cost: u32) {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        diagnostic::draw_row(l, "model", row as _, cost, meter.remaining());
        if meter.charge(cost).is_err() {
            ffi::lua_pushnil(l);
            ffi::lua_error(l);
        }
    }
}

// All variable-size scratch, including parent worlds, lives in the metered
// Luau arena. No native owner or mutable pose can escape a failed draw.
unsafe extern "C-unwind" fn submit(l: State) -> i32 {
    unsafe {
        let start = ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(1));
        let len = ffi::lua_tointeger(l, ffi::lua_upvalueindex(2)) as usize;
        // Constructed only by push, from Vm::_models. The pair of upvalues
        // stays private and immutable through every checkpoint and restore.
        let mut bytes = std::slice::from_raw_parts(start.cast::<u8>(), len);
        let model = Model::read(&mut bytes).expect("admitted model");
        if let Err(detail) = expand(l, model) {
            text(l, detail);
            ffi::lua_error(l);
        }
        1
    }
}

// Arguments are the existing private mesh list, the root affine, numeric
// clip clocks, numeric node overrides and the ordinary material row.
unsafe fn expand(l: State, m: Model<'_>) -> Result<(), &'static str> {
    unsafe {
        let root = Affine3A::from_cols_array(&read(l, 2));
        let mut row = ffi::lua_objlen(l, 1);
        charge(l, row + 1, (m.node_count * 15 + m.clip_count) as u32);
        ffi::lua_createtable(l, m.node_count as _, 0); // 6: hidden subtrees
        ffi::lua_createtable(l, m.node_count as _, m.node_count as _); // 7: poses
        for (index, node) in m.nodes().enumerate() {
            let (parent, mut hidden) = if let Some(i) = node.parent {
                ffi::lua_rawgeti(l, 6, (i + 1) as _);
                let hidden = ffi::lua_toboolean(l, -1) != 0;
                ffi::lua_pop(l, 1);
                ffi::lua_rawgeti(l, 7, (i + 1) as _);
                let parent = Affine3A::from_cols_array(&read(l, -1));
                ffi::lua_pop(l, 1);
                (parent, hidden)
            } else {
                (root, false)
            };
            let mut local = if ffi::lua_isnil(l, 3) != 0 {
                node.local
            } else {
                node.sample(|i| {
                    charge(l, row + 1, 2);
                    let time = if ffi::lua_rawgeti(l, 3, (i + 1) as _) == ffi::LUA_TNIL {
                        None
                    } else {
                        Some(ffi::lua_tonumber(l, -1))
                    };
                    ffi::lua_pop(l, 1);
                    Ok(time)
                })?
            };
            if ffi::lua_isnil(l, 4) == 0 {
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
            if hidden {
                ffi::lua_pushboolean(l, 1);
                ffi::lua_rawseti(l, 6, (index + 1) as _);
            }
            vector(l, &world);
            if !node.name.is_empty() {
                text(l, node.name);
                ffi::lua_pushvalue(l, -2);
                ffi::lua_rawset(l, 7);
            }
            ffi::lua_rawseti(l, 7, (index + 1) as _);
            if hidden {
                continue;
            }
            for part in node.first..node.first + node.count {
                row += 1;
                charge(l, row, View::MESH_FIELDS as u32 + 1);
                ffi::lua_createtable(l, View::MESH_FIELDS as _, 0);
                for i in 1..=View::MESH_FIELDS {
                    match i {
                        1..=3 => ffi::lua_pushnumber(l, world[i + 8].into()),
                        17 => ffi::lua_pushinteger(l, (m.first + part) as _),
                        18.. => ffi::lua_pushnumber(l, world[i - 18].into()),
                        _ => {
                            ffi::lua_rawgeti(l, 5, i as _);
                        }
                    }
                    ffi::lua_rawseti(l, -2, i as _);
                }
                ffi::lua_rawseti(l, 1, row as _);
            }
        }
        ffi::lua_setreadonly(l, 7, 1);
        Ok(())
    }
}
