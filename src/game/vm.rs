//! Same-instance snapshots of a quiescent interpreter. The only pointers outside the
//! arena are immutable native code/data and host hooks whose owners outlive the VM.
#[path = "arena.rs"]
mod arena;
#[cfg(test)]
#[path = "baseline.rs"]
mod baseline;
mod diagnostic;
mod hud;
mod models;
mod shader;

use super::{
    ConfirmedSave, Context, Fault, Game, MeshDraw, Motion, Outcome, OutcomeKind, SaveRow, Screen,
    Sound, View, Viewports,
};
use crate::{
    Sample,
    cartridge::scene::{Property, Scene},
    host::{Bindings, Meter, Stop},
};
pub(super) use arena::Image;
use arena::{Arena, allocator};
use ax_graphics::canvas::{Quad, Scale};
pub use diagnostic::Diagnostics;
use diagnostic::{DrawCall, guest_call};
use mlua::ffi;
use std::{collections::BTreeMap, ffi::CStr, ptr, rc::Rc, time::Instant};

type State = *mut ffi::lua_State;

// X11 can change LC_CTYPE between init and playback. Luau's byte case
// operations use the calling thread's C library. Keep the locale outside
// the rollback image and its guard outside the protected Lua stack.
#[cfg(target_os = "linux")]
mod case {
    use super::Fault;

    pub(super) struct Locale(libc::locale_t);
    pub(super) struct Restore<'a> {
        previous: libc::locale_t,
        _active: &'a Locale,
    }

    impl Locale {
        pub(super) fn new() -> Result<Self, Fault> {
            let locale = unsafe {
                libc::newlocale(libc::LC_CTYPE_MASK, c"C".as_ptr(), std::ptr::null_mut())
            };
            if locale.is_null() {
                return Err("cannot create Game character locale".into());
            }
            Ok(Self(locale))
        }

        pub(super) fn enter(&self) -> Result<Restore<'_>, Fault> {
            let previous = unsafe { libc::uselocale(self.0) };
            if previous.is_null() {
                return Err("cannot select Game character locale".into());
            }
            Ok(Restore {
                previous,
                _active: self,
            })
        }
    }

    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            // The previous handle (possibly LC_GLOBAL_LOCALE) stays valid
            // through this synchronous dispatch on the same thread.
            unsafe { libc::uselocale(self.previous) };
        }
    }

    impl Drop for Locale {
        fn drop(&mut self) {
            unsafe { libc::freelocale(self.0) };
        }
    }
}

pub(super) struct Vm {
    l: State,
    #[cfg(target_os = "linux")]
    locale: case::Locale,
    arena: Rc<Arena>,
    meter: Box<Meter>,
    paint: Box<Paint>,
    models: Option<Rc<crate::cartridge::ModelData>>,
    material_remap: Option<Rc<crate::cartridge::Remap>>,
    _skins: Option<Rc<crate::cartridge::AssetBytes>>,
    _animations: Option<Rc<crate::cartridge::Animations>>,
    diagnostics: Option<Diagnostics>,
    #[cfg(test)]
    pub(super) calls: Vec<&'static str>,
    #[cfg(test)]
    pub(super) spent: u32,
}

impl Drop for Vm {
    fn drop(&mut self) {
        unsafe { ffi::lua_close(self.l) };
    }
}

unsafe extern "C-unwind" fn interrupt(l: State, gc: i32) {
    // GC callbacks cannot unwind. The deadline is also checked after collection.
    if gc < 0 {
        unsafe {
            let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
            if meter.luau_interrupt().is_err() {
                ffi::lua_pushnil(l);
                ffi::lua_error(l);
            }
        }
    }
}

fn scan_units(bytes: u64) -> u32 {
    u32::try_from(bytes.div_ceil(64)).unwrap_or(u32::MAX)
}

// Luau's matcher interrupts at every start and recursive retry. Only the
// trusted wrapper can price that interval, or enter a replacement callback
// at the ordinary rate. Restore the previous rate before a guest handler
// can resume, including after errors in nested matches and replacements.
unsafe extern "C-unwind" fn pattern_call(l: State) -> i32 {
    // The pinned Luau VM throws C++ exceptions across C-unwind. Catching
    // here would hide the failing replacement's stack from the DevKit.
    struct Rate<'a>(&'a Meter, u32);
    impl Drop for Rate<'_> {
        fn drop(&mut self) {
            self.0.interrupt_cost.set(self.1);
        }
    }
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        let units = scan_units(ffi::lua_tonumber(l, 1) as u64).max(1);
        let _rate = Rate(meter, meter.interrupt_cost.replace(units));
        ffi::lua_call(l, ffi::lua_gettop(l) - 2, ffi::LUA_MULTRET);
        ffi::lua_gettop(l) - 1
    }
}

// Trusted authority supplies an expansion or comparison bound, then the
// operands scanned by Luau (including strings used as numeric arguments).
unsafe extern "C-unwind" fn charge_scan(l: State) -> i32 {
    unsafe {
        let nargs = ffi::lua_gettop(l);
        let mut bytes = ffi::lua_tonumber(l, 1) as u64;
        for i in 2..=nargs {
            match ffi::lua_type(l, i) {
                ffi::LUA_TSTRING => bytes += ffi::lua_objlen(l, i) as u64,
                // A unary byte transform can coerce a number (at most 48 bytes).
                ffi::LUA_TNUMBER if nargs == 2 => bytes += 1,
                _ => {}
            }
        }
        // A repeated string can exceed both the VM and a u32 work count.
        let units = scan_units(bytes);
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        if meter.charge(units).is_err() {
            ffi::lua_pushnil(l);
            ffi::lua_error(l);
        }
    }
    0
}

unsafe fn charge_draw(l: State, meter: &Meter, name: DrawCall, row: i64, cost: u32) {
    unsafe {
        // Keep the last attempted row too. The interpreter can exhaust the
        // shared allowance between two successful native charges.
        diagnostic::draw_row(l, name, row, cost, meter.remaining());
        if meter.charge(cost).is_err() {
            ffi::lua_pushnil(l);
            ffi::lua_error(l);
        }
    }
}

// Only the trusted paint wrapper holds this callback. Charge each row
// before it enters the private list, while the original caller is live.
unsafe extern "C-unwind" fn record_draw(l: State) -> i32 {
    unsafe {
        let list = &*ffi::lua_tolightuserdata(l, ffi::lua_upvalueindex(1)).cast::<Paint>();
        let kind = ffi::lua_tostring(l, 1);
        if kind.is_null() {
            ffi::lua_error(l);
        }
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        let (name, fields) = match CStr::from_ptr(kind).to_bytes() {
            b"source" => diagnostic::source_fault(l),
            b"map" => diagnostic::model_fault(l, "map"),
            b"clip" => diagnostic::model_fault(l, "clip"),
            b"material" => diagnostic::model_fault(l, "material"),
            b"saved_material" => diagnostic::model_fault(l, "saved_material"),
            b"visible" => diagnostic::model_fault(l, "visible"),
            b"fog" => {
                let start = ffi::lua_tonumber(l, 3) as f32;
                let finish = ffi::lua_tonumber(l, 4) as f32;
                if finish - start < f32::MIN_POSITIVE {
                    ffi::luaL_error(
                        l,
                        c"fog distances must stay distinct at render precision".as_ptr(),
                    );
                }
                charge_draw(l, meter, DrawCall::Camera, 1, 3);
                list.fog.set(Some(ax_graphics::Fog {
                    color: ffi::lua_tointeger(l, 2) as u32,
                    start,
                    finish,
                }));
                return 0;
            }
            b"skinned_nodes" => diagnostic::model_fault(l, "skinned_nodes"),
            b"modulate" => {
                let caller = if ffi::lua_tointeger(l, 3) == 1 {
                    DrawCall::Mesh
                } else {
                    DrawCall::Model
                };
                // A slot, tint and emission scale. No transform or additional mesh row.
                charge_draw(l, meter, caller, ffi::lua_tointeger(l, 2), 3);
                return 0;
            }
            b"rect" => (DrawCall::Rect, View::RECT_FIELDS),
            b"mesh" => {
                // Independent optional lanes for emission and the source rectangle.
                let extra = [3, 6]
                    .into_iter()
                    .filter(|&i| ffi::lua_type(l, i) == ffi::LUA_TTABLE)
                    .count();
                (DrawCall::Mesh, View::MESH_FIELDS + 4 * extra)
            }
            kind @ (b"light" | b"local_light") => {
                let count = ffi::lua_tointeger(l, 3) as usize;
                let (fields, limit, name) = if kind == b"local_light" {
                    (
                        View::LOCAL_LIGHT_FIELDS,
                        ax_graphics::LOCAL_LIGHT_LIMIT,
                        "local",
                    )
                } else {
                    (
                        View::LIGHT_FIELDS,
                        ax_graphics::DIRECTIONAL_LIMIT,
                        "directional",
                    )
                };
                if count > limit {
                    diagnostic::light_limit(l, name, count, limit);
                }
                let shadows = ffi::lua_tointeger(l, 4) as usize;
                if shadows > ax_graphics::SHADOW_LIMIT {
                    diagnostic::light_limit(l, "shadowed", shadows, ax_graphics::SHADOW_LIMIT);
                }
                (DrawCall::Light, fields + usize::from(shadows != 0))
            }
            b"shader" => return shader::record(l, list, meter, None),
            b"effect" => return shader::record(l, list, meter, Some(shader::Domain::Canvas)),
            b"screen" => return shader::record(l, list, meter, Some(shader::Domain::Screen)),
            b"surface" => return shader::record(l, list, meter, Some(shader::Domain::Surface)),
            b"binding" => return hud::record(l, &list.hud, meter, "binding"),
            b"mouse" => return hud::record(l, &list.hud, meter, "mouse"),
            b"project" => return hud::record(l, &list.hud, meter, "project"),
            b"canvas" => return hud::record(l, &list.hud, meter, "canvas"),
            b"sprite" => return hud::record(l, &list.hud, meter, "sprite"),
            b"text" => return hud::record(l, &list.hud, meter, "text"),
            b"text_size" => return hud::record(l, &list.hud, meter, "text_size"),
            _ => ffi::lua_error(l),
        };
        let mut work = fields as u32 + 1;
        if name == DrawCall::Mesh {
            match ffi::lua_type(l, 5) {
                ffi::LUA_TTABLE => {
                    ffi::lua_rawgetfield(l, 5, c"work".as_ptr());
                    work += ffi::lua_tointeger(l, -1) as u32;
                    ffi::lua_pop(l, 1);
                }
                ffi::LUA_TNUMBER => {
                    let parts = ffi::lua_tointeger(l, 5) as u32;
                    work += parts.saturating_sub(1) * View::MODEL_PART;
                }
                _ => {}
            }
        }
        charge_draw(l, meter, name, ffi::lua_tointeger(l, 2), work);
        if name == DrawCall::Mesh {
            let draw = read_mesh(l);
            // Finish borrowing before any Luau call can unwind.
            let row = {
                let mut meshes = list.meshes.borrow_mut();
                let index = meshes.len();
                meshes.push(draw);
                index
            };
            ffi::lua_pushinteger(l, row as _);
            return 1;
        }
    }
    0
}

#[derive(Default)]
struct Paint {
    fog: std::cell::Cell<Option<ax_graphics::Fog>>,
    shaders: Option<Rc<crate::cartridge::AssetBytes>>,
    hud: hud::List,
    effects: std::cell::RefCell<super::ShaderRuns>,
    meshes: std::cell::RefCell<Vec<MeshDraw>>,
}

fn imported(asset: usize) -> MeshDraw {
    MeshDraw {
        asset,
        basis: glam::Mat3::IDENTITY.to_cols_array(),
        offset: [0.; 3],
        rgb: None,
        factors: None,
        motion: Motion::Rest,
        standard: None,
        surface: ax_graphics::Surface::default(),
    }
}

// Capture the arguments of the trusted mesh call while the original caller
// is live. No reference to Game's transform or material survives submission.
unsafe fn read_mesh(l: State) -> MeshDraw {
    unsafe {
        let number = |i| ffi::lua_tonumber(l, i) as f32;
        let mut draw = imported(ffi::lua_tointeger(l, 7) as usize);
        if ffi::lua_type(l, 3) == ffi::LUA_TTABLE {
            let [r, g, b, map] = models::read_floats(l, 3);
            draw.surface.emissive = [r, g, b];
            draw.surface.maps[3] = map as u16;
        } else {
            draw.surface.glow = number(3);
        }
        if ffi::lua_gettop(l) == 7 {
            // ax.model supplies the transform and flags when expanding nodes.
            return draw;
        }
        if ffi::lua_isnil(l, 4) == 0 {
            let world = models::read_floats(l, 4);
            if !crate::cartridge::scene::valid_world(&world) {
                ffi::luaL_error(l, c"invalid or singular mesh transform".as_ptr());
            }
            draw.basis.copy_from_slice(&world[..9]);
            draw.offset.copy_from_slice(&world[9..]);
        } else {
            draw.offset = [number(8), number(9), number(10)];
        }
        if ffi::lua_type(l, 6) == ffi::LUA_TTABLE {
            draw.surface.source = models::read_floats(l, 6).map(|v| v as u16);
        }
        if ffi::lua_isnil(l, 11) == 0 {
            draw.rgb = Some(ffi::lua_tointeger(l, 11) as u32);
        }
        if ffi::lua_isnil(l, 12) == 0 {
            draw.motion = Motion::Clip(ffi::lua_tointeger(l, 22) as u8, number(12));
        }
        if ffi::lua_isnil(l, 13) == 0 {
            draw.standard = Some([number(13), number(14), number(15)]);
        }
        draw.surface.opacity = number(16);
        draw.surface.ao = number(17);
        draw.surface.flags = ffi::lua_tointeger(l, 18) as u32;
        for (map, slot) in draw.surface.maps.iter_mut().zip(19..=21) {
            *map = ffi::lua_tointeger(l, slot) as u16;
        }
        draw
    }
}

// All counts originate in the wrapper. Check the combined payload again
// before allocating native vectors against the retained view reservation.
unsafe fn draw_rows<T>(l: State, available: &mut usize, out: &mut Vec<T>) -> usize {
    unsafe {
        ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
        let count = ffi::lua_objlen(l, -1);
        reserve_rows(l, available, out, count);
        count
    }
}

unsafe fn reserve_rows<T>(l: State, available: &mut usize, out: &mut Vec<T>, count: usize) {
    if count > *available / size_of::<T>() {
        unsafe { ffi::lua_error(l) };
    }
    *available -= count * size_of::<T>();
    out.reserve_exact(count);
}

impl Vm {
    #[cfg(test)]
    pub(super) fn requested_bytes(&self) -> u64 {
        self.arena.requested.get()
    }

    pub(super) fn new(
        source: &str,
        context: &Context,
        scene: Option<&Scene<'_>>,
        rom: Option<&crate::cartridge::Rom<'_>>,
        diagnostics: Option<Diagnostics>,
        starts: &[Option<(u32, &[u8])>],
        generation_work: u32,
    ) -> Result<Self, Fault> {
        let assets = || rom.into_iter().flat_map(|r| r.declarations());
        // Count each logical declaration, including any shared rig, once.
        let mut nodes = 0;
        let mut catalog_work = rom.map_or(0, |r| {
            r.samples().len()
                + 4 * r.audio().music_count()
                + r.sky_names().count()
                + r.material_work()
        });
        for (first, mesh, model) in assets() {
            catalog_work += 3;
            if let Some(skin) = mesh.skin {
                // Only raw inspection and admission may walk unindexed clips.
                if skin.clip_count() != 0
                    && skin
                        .tracks
                        .is_none_or(|t| t.joints.len() != skin.joint_count())
                {
                    return Err("missing skin animation index".into());
                }
                nodes += skin.joint_count();
                catalog_work += skin.clip_count();
            }
            if let Some(model) = model {
                if model.clip_count != 0 && rom.and_then(|r| r.tracks(first)).is_none() {
                    return Err("missing model animation index".into());
                }
                nodes += model.node_count;
                catalog_work += model.clip_count;
            }
        }
        let super::compile::Chunks {
            wrapper,
            guest,
            reads,
        } = super::compile::compile(source, diagnostics.as_ref())?;
        // Reserve the full setup before allocating hierarchies or starting
        // Game code. Protected batches below share the prepaid balance.
        catalog_work += nodes * models::ROW_WORK;
        let scene_work = scene.map_or(0, |s| s.work as usize);
        let setup_work =
            context.teams.len() * 2 + context.params.len() + scene_work + catalog_work + 1;
        let available = Game::STARTUP_WORK - generation_work;
        if setup_work > available as usize {
            if let Some(capture) = &diagnostics {
                capture.setup_refused(available, setup_work, catalog_work, scene_work);
            }
            return Err(Fault::Guest("load", Some(Stop::Work)));
        }
        let mut meter = Box::new(Meter::budget(available - setup_work as u32));
        meter.queries.scene = scene.and_then(Scene::shapes);
        let skins = || assets().filter_map(|(_, mesh, _)| mesh.skin.map(|skin| (mesh.id, skin)));
        let motions: Vec<_> = skins()
            .map(|(_, skin)| {
                let ids: Vec<_> = if skin.named().is_some() {
                    skin.clip_ids().collect()
                } else {
                    vec![]
                };
                (skin.motions(), ids)
            })
            .collect();
        let groups = || {
            assets().filter_map(|(_, mesh, model)| {
                model.filter(|m| m.rig.is_none()).map(|m| (mesh.id, m))
            })
        };
        let bindings: Vec<_> = groups().map(|(_, m)| m.bindings()).collect();
        let arena = Rc::new(Arena::new(Game::HEAP_BYTES));
        if let Some(capture) = &diagnostics {
            capture.setup(&meter, setup_work);
            arena.loading.set(Some(Default::default()));
        }
        let report_load = |fault: &Fault| {
            if let Some(capture) = &diagnostics {
                capture.load_failure(fault, nodes, arena.loading.take());
            }
        };
        #[cfg(target_os = "linux")]
        let locale = case::Locale::new()?;
        let l = unsafe { ffi::lua_newstate(allocator, Rc::as_ptr(&arena).cast_mut().cast()) };
        if l.is_null() {
            let fault = Fault::Guest("load", Some(Stop::Memory));
            report_load(&fault);
            return Err(fault);
        }
        let mut vm = Self {
            l,
            #[cfg(target_os = "linux")]
            locale,
            arena: arena.clone(),
            meter,
            paint: Box::new(Paint {
                shaders: rom.and_then(|r| r.shaders.clone()),
                hud: hud::List::new(rom.and_then(|r| r.fonts.clone())),
                ..Paint::default()
            }),
            models: rom.and_then(|r| r.models.clone()),
            material_remap: rom.and_then(|r| r.material_remap()),
            _skins: rom.and_then(|r| r.skins.clone()),
            _animations: rom.and_then(|r| r.animations.clone()),
            diagnostics: diagnostics.clone(),
            #[cfg(test)]
            calls: Vec::new(),
            #[cfg(test)]
            spent: 0,
        };
        unsafe {
            // The stable Box outlives lua_close, including after an arena restore.
            // No other application can replace the callbacks or their userdata.
            let hooks = &mut *ffi::lua_callbacks(l);
            hooks.userdata = ptr::from_ref(&*vm.meter).cast_mut().cast();
            hooks.interrupt = Some(interrupt);
            if let Some(capture) = &vm.diagnostics {
                capture.attach(l);
            }
        }
        let hierarchies =
            models::prepare(&mut vm, groups(), skins(), nodes, &reads).inspect_err(report_load)?;
        let mut missing = None;
        let module = vm.run("load", 0, |l| unsafe {
            ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
            diagnostic::install(l);
            for open in [
                ffi::luaopen_base as ffi::lua_CFunction,
                ffi::luaopen_bit32,
                ffi::luaopen_buffer,
                ffi::luaopen_math,
                ffi::luaopen_string,
                ffi::luaopen_table,
                ffi::luaopen_utf8,
            ] {
                ffi::lua_pushcfunction(l, open);
                ffi::lua_call(l, 0, 0);
            }
            crate::host::scalar::install(l);
            load(l, c"authority", &wrapper, 0);
            ffi::lua_call(l, 0, 1);
            push_context(l, context, starts);
            ffi::lua_createtable(l, 0, 0);
            let mut count = 0;
            let (rigid, skinned) = hierarchies.split_at(bindings.len());
            let mut keys = motions.iter().zip(skinned);
            let mut models = bindings.iter().zip(rigid);
            let mut start = 0;
            let rest = rom
                .and_then(|r| r.models.as_deref())
                .map_or(&[][..], |table| table.rest.as_slice());
            for (index, mesh, model) in assets() {
                ffi::lua_pushlstring(l, mesh.id.as_ptr().cast(), mesh.id.len());
                let fields = mesh.images.map_or(4, |images| {
                    if images.mixed_sizes() {
                        7 + 2 * images.layers as i32
                    } else {
                        7
                    }
                });
                ffi::lua_createtable(l, fields, 0);
                ffi::lua_pushnumber(l, index as f64);
                ffi::lua_rawseti(l, -2, 1);
                ffi::lua_pushnumber(l, f64::from(mesh.images.map_or(0, |i| i.layers)));
                ffi::lua_rawseti(l, -2, 2);
                if let Some(images) = mesh.images {
                    // Slots 5 and 6 bound a source rectangle for the imported
                    // finish. A replacement may select just the larger maps.
                    let mut common = images.size;
                    if images.mixed_sizes() {
                        for (layer, size) in images.sizes().enumerate() {
                            for (i, side) in size.into_iter().enumerate() {
                                common[i] = common[i].min(side);
                                ffi::lua_pushnumber(l, f64::from(side));
                                ffi::lua_rawseti(l, -2, (8 + layer * 2 + i) as _);
                            }
                        }
                    }
                    for (i, side) in common.into_iter().enumerate() {
                        ffi::lua_pushnumber(l, f64::from(side));
                        ffi::lua_rawseti(l, -2, (5 + i) as _);
                    }
                    ffi::lua_pushboolean(l, mesh.material.is_some() as _);
                    ffi::lua_rawseti(l, -2, 7);
                }
                if let Some(model) = model.filter(|m| m.rig.is_none()) {
                    let (keys, &hierarchy) = models.next().expect("prepared hierarchy");
                    let tracks = rom.and_then(|r| r.tracks(index));
                    models::push(l, model, rest, start, keys, hierarchy, tracks);
                    start += model.node_count;
                    ffi::lua_rawseti(l, -2, 3);
                } else if let Some(skin) = mesh.skin {
                    let ((bindings, ids), &hierarchy) = keys.next().expect("prepared skin");
                    models::push_skin(l, skin, bindings, ids, hierarchy);
                    if model.is_none() && mesh.material.is_some() {
                        int_field(l, c"material_count", 1);
                    }
                    ffi::lua_rawseti(l, -2, 3);
                }
                // Charge and reserve every placement. Keep the immutable
                // primitive references in the same directory as material slots.
                if let Some(skin) = mesh.skin.filter(|s| !s.links.is_empty()) {
                    let table = rom.and_then(|r| r.models.as_deref()).expect("model table");
                    ffi::lua_pushinteger(l, table.link_offset(skin) as _);
                    ffi::lua_rawseti(l, -2, 0);
                    ffi::lua_pushinteger(l, skin.placements().len() as _);
                    ffi::lua_rawseti(l, -2, 4);
                } else if let Some(model) = model {
                    ffi::lua_pushinteger(l, model.parts as _);
                    ffi::lua_rawseti(l, -2, 4);
                }
                if let Some(m) = model.filter(|m| m.materials.count > 0) {
                    ffi::lua_rawgeti(l, -1, 3);
                    models::push_materials(l, m);
                    let table = rom.and_then(|r| r.models.as_deref()).expect("model table");
                    int_field(l, c"material_count", m.materials.count as _);
                    int_field(l, c"slot_offset", table.slot_offset(m.materials) as _);
                    ffi::lua_pop(l, 1);
                }
                ffi::lua_rawset(l, -3);
                count += 1;
            }
            if let Some(scene) = scene {
                push_scene(l, scene, rom);
            } else {
                ffi::lua_pushnil(l);
            }
            ffi::lua_insert(l, -2); // records, assets
            ffi::lua_pushinteger(l, count);
            ffi::lua_createtable(l, 0, rom.map_or(0, |r| r.samples().len() as _));
            for (index, sample) in rom.into_iter().flat_map(|r| r.samples()).enumerate() {
                ffi::lua_pushlstring(l, sample.id.as_ptr().cast(), sample.id.len());
                ffi::lua_pushinteger(l, index as _);
                ffi::lua_rawset(l, -3);
            }
            ffi::lua_createtable(l, 0, rom.map_or(0, |r| r.audio().music_count() as _));
            for (index, (id, track)) in rom.into_iter().flat_map(|r| r.audio().music()).enumerate()
            {
                use crate::cartridge::Track;
                // A module has order positions and no PCM loop point.
                let (end, loop_end) = match track {
                    Track::Stream(s) => (s.frames, s.loop_frames.map_or(0., |r| f64::from(r.end))),
                    Track::Module { orders, .. } => (orders, -1.),
                };
                ffi::lua_pushlstring(l, id.as_ptr().cast(), id.len());
                ffi::lua_createtable(l, 3, 0);
                ffi::lua_pushinteger(l, (index + 1) as _);
                ffi::lua_rawseti(l, -2, 1);
                ffi::lua_pushnumber(l, end.into());
                ffi::lua_rawseti(l, -2, 2);
                ffi::lua_pushnumber(l, loop_end);
                ffi::lua_rawseti(l, -2, 3);
                ffi::lua_rawset(l, -3);
            }
            if let Some(rom) = rom.filter(|r| r.sky_names().next().is_some()) {
                ffi::lua_createtable(l, 0, rom.sky_names().count() as _);
                for (i, (name, _)) in rom.sky_names().enumerate() {
                    ffi::lua_pushlstring(l, name.as_ptr().cast(), name.len());
                    ffi::lua_pushinteger(l, i as _);
                    ffi::lua_rawset(l, -3);
                }
            } else {
                ffi::lua_pushnil(l);
            }
            ffi::lua_pushcfunction(l, crate::collision::game::query);
            ffi::lua_pushcfunction(l, read_input);
            ffi::lua_pushcfunction(l, freeze_tree);
            ffi::lua_pushcfunction(l, charge_scan);
            ffi::lua_pushcfunction(l, pattern_call);
            // The loader and authority share only the guest table, never trusted globals.
            Bindings::Game.push(l);
            load(l, c"game", &guest, ffi::lua_gettop(l));
            guest_call(l, 14, 4);
            ffi::lua_rawsetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.cart".as_ptr());
            for (key, name) in [
                (c"ax.draw", "draw"),
                (c"ax.update", "update"),
                (c"ax.init", "init"),
            ] {
                if ffi::lua_type(l, -1) != ffi::LUA_TFUNCTION {
                    missing = Some(name);
                }
                ffi::lua_rawsetfield(l, ffi::LUA_REGISTRYINDEX, key.as_ptr());
            }
        });
        if let Some(capture) = &diagnostics {
            let mut heap = arena.loading.get().unwrap();
            unsafe { capture.loaded(l, module.is_ok(), nodes, &vm.meter, heap) };
            // The init peak includes every block kept by the module.
            if module.is_ok() {
                heap.heap_peak_bytes = heap.live;
                heap.refusal = None;
                arena.loading.set(Some(heap));
            }
        }
        module.inspect_err(report_load)?;
        if let Some(name) = missing {
            return Err(Fault::Callback(name));
        }
        let init = vm.run("init", 1, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.init".as_ptr());
            guest_call(l, 0, 0);
        });
        if let Some(capture) = &diagnostics {
            capture.initialized(&vm.meter, arena.loading.take().unwrap());
        }
        init?;
        Ok(vm)
    }

    // Load, init and model batches keep their changes. Collect at the
    // successful boundary, still inside the protected call and watchdog.
    fn run(
        &mut self,
        phase: &'static str,
        native_units: u32,
        mut work: impl FnMut(State),
    ) -> Result<(), Fault> {
        self.protected(phase, native_units, |l| unsafe {
            work(l);
            ffi::lua_settop(l, 0);
            ffi::lua_gc(l, ffi::LUA_GCCOLLECT, 0);
            ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
        })
    }

    // Updates collect fully for large growth or high occupancy. Smaller growth
    // uses one native step with at least 16 KiB of allocation debt and one KiB
    // per KiB of net growth.
    fn run_update(
        &mut self,
        native_units: u32,
        mut work: impl FnMut(State),
    ) -> Result<Option<usize>, Fault> {
        let measure = self.diagnostics.is_some();
        let mut bytes = None;
        self.protected("update", native_units, |l| unsafe {
            let entry = diagnostic::luau_bytes(l);
            work(l);
            let after_work = diagnostic::luau_bytes(l);
            ffi::lua_settop(l, 0);
            let growth = after_work.saturating_sub(entry);
            const FULL_GROWTH: usize = 64 << 10;
            if growth >= FULL_GROWTH || after_work >= Game::HEAP_BYTES * 3 / 4 {
                ffi::lua_gc(l, ffi::LUA_GCCOLLECT, 0);
            } else {
                let debt = growth.div_ceil(1024).max(16) as i32;
                ffi::lua_gc(l, ffi::LUA_GCSTEP, debt);
            }
            ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
            if measure {
                bytes = Some(diagnostic::luau_bytes(l));
            }
        })?;
        Ok(bytes)
    }

    // Draw and observe use this directly. Restoring the checkpoint discards
    // the entire call, including its garbage, without sweeping the live game.
    fn protected<F: FnMut(State)>(
        &mut self,
        phase: &'static str,
        native_units: u32,
        mut work: F,
    ) -> Result<(), Fault> {
        unsafe extern "C-unwind" fn invoke<F: FnMut(State)>(l: State) -> i32 {
            unsafe {
                let work = &mut *ffi::lua_tolightuserdata(l, 1).cast::<F>();
                ffi::lua_settop(l, 0);
                work(l);
            }
            0
        }
        #[cfg(target_os = "linux")]
        let _locale = self.locale.enter()?;
        let allowance = match phase {
            "load" | "init" => self.meter.remaining(),
            "update" => Game::UPDATE_WORK,
            "draw" => Game::DRAW_WORK,
            _ => Game::BASE_WORK,
        };
        let deadline = self.meter.begin(allowance, Game::WATCHDOG);
        #[cfg(test)]
        self.meter.charge(self.spent).unwrap();
        if self.meter.charge(native_units).is_err() {
            self.meter.end();
            if phase == "init"
                && let Some(capture) = &self.diagnostics
            {
                capture.work_stop(phase, None, &self.meter);
            }
            return Err(Fault::Guest(phase, self.meter.take_stop()));
        }
        // cpcall protects even the initial closure/stack allocation, unlike pushing
        // a C closure and then entering pcall. The work borrow is synchronous only.
        let status =
            unsafe { ffi::lua_cpcall(self.l, invoke::<F>, ptr::from_mut(&mut work).cast()) };
        #[cfg(test)]
        self.calls.push(phase);
        self.meter.end();
        // luau_load may report a generic error and a guest pcall can even
        // return success to us. The arena's refusal survives either outcome.
        let refused = self.arena.refused.take();
        let memory = self
            .diagnostics
            .as_ref()
            .is_some_and(Diagnostics::take_memory);
        let oom = status == ffi::LUA_ERRMEM || memory || refused;
        let stop = if Instant::now() >= deadline {
            Some(Stop::HostTimeout)
        } else {
            self.meter.take_stop().or(oom.then_some(Stop::Memory))
        };
        if let Some(capture) = &self.diagnostics {
            unsafe {
                capture.finish(
                    self.l,
                    status == ffi::LUA_ERRRUN,
                    stop,
                    phase,
                    &self.meter,
                    deadline,
                )
            };
        }
        unsafe { ffi::lua_settop(self.l, 0) };
        if status != ffi::LUA_OK || stop.is_some() {
            return Err(Fault::Guest(phase, stop));
        }
        Ok(())
    }

    pub(super) fn set_binding_labels(&mut self, labels: Rc<dyn super::BindingLabels>) {
        self.paint.hud.labels = Some(labels);
    }

    pub(super) fn save(&self) -> Image {
        self.arena.snapshot(false)
    }

    pub(super) fn restore(&mut self, image: &Image) -> Result<(), String> {
        if self.arena.restore(image) {
            Ok(())
        } else {
            Err("incompatible Game checkpoint".into())
        }
    }

    // Raw field and optional array index only. Even interning a key is
    // rolled back, as for draw. Never call a cart accessor or metamethod.
    pub(super) fn observe(
        &mut self,
        names: &[(String, Option<u8>)],
    ) -> Result<Vec<Result<i32, super::WatchError>>, Fault> {
        use super::WatchError::*;
        let image = self.save();
        let mut row = Vec::with_capacity(names.len());
        let result = self.protected("observe", 2 + 3 * names.len() as u32, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.cart".as_ptr());
            ffi::lua_rawgetfield(l, -1, c"sample".as_ptr());
            let table = || match ffi::lua_type(l, -1) {
                ffi::LUA_TTABLE => Ok(()),
                ffi::LUA_TNIL => Err(Missing),
                _ => Err(ExpectedTable),
            };
            if let Err(error) = table() {
                row.resize(names.len(), Err(error));
                return;
            }
            for (key, index) in names {
                ffi::lua_settop(l, 2);
                ffi::lua_pushlstring(l, key.as_ptr().cast(), key.len());
                ffi::lua_rawget(l, -2);
                if let Some(i) = index {
                    if let Err(error) = table() {
                        row.push(Err(error));
                        continue;
                    }
                    ffi::lua_rawgeti(l, -1, (*i).into());
                }
                row.push(match ffi::lua_type(l, -1) {
                    ffi::LUA_TNIL => Err(Missing),
                    ffi::LUA_TNUMBER => {
                        let n = ffi::lua_tonumber(l, -1);
                        (f64::from(n as i32) == n).then_some(n as i32).ok_or(NotI32)
                    }
                    _ => Err(NotNumber),
                });
            }
        });
        self.restore(&image).map_err(Fault::Host)?;
        result.map(|()| row)
    }

    // Called only inside Game::draw's save/restore pair. The trusted wrapper
    // bounds and validates the private dense list; no guest references escape.
    pub(super) fn draw(
        &mut self,
        slot: Option<u8>,
        locals: &[u8],
        screen: Screen,
        previous: &[View],
    ) -> Result<View, Fault> {
        const RESULTS: usize = 8;
        let index = previous.len();
        // Local light count, screen mapping and at most one canvas transform (three results).
        // List work shares the interpreter budget through record_draw.
        if screen.size.contains(&0) {
            return Err(Fault::TargetSize);
        }
        // A narrow target may still fit a grid or a shared screen. Avoid
        // exposing zero dimensions before Game has chosen its layout.
        let split = Viewports::new(locals.len(), false);
        let grid = Viewports::new(locals.len(), true);
        let dimensions = |layout: Viewports| {
            if layout.fits(screen.size) {
                let [_, _, w, h] = layout.rect(screen.size, index);
                [w, h]
            } else {
                screen.size
            }
        };
        let [width, height] = dimensions(split);
        let [grid_width, grid_height] = dimensions(grid);
        let mut available = View::RECORDING_BYTES - size_of::<View>();
        let mut camera = None;
        let mut lights = None;
        let mut local_lights = Vec::new();
        let mut shadows = [None; ax_graphics::SHADOW_LIMIT];
        let mut rects = Vec::new();
        let mut meshes = Vec::new();
        let mut joints = Vec::new();
        let mut submitted = Vec::new();
        let list = ptr::from_ref(&*self.paint);
        let directory = self.models.clone();
        let remap = self.material_remap.clone();
        let mut canvas = None;
        let mut shared = false;
        let mut tiled = false;
        let fixed = (RESULTS + 9 + 1 + 4 + 3 + locals.len()) as u32;
        if let Some(capture) = &self.diagnostics {
            capture.begin_view(index, fixed);
        }
        let painted = self.protected("draw", fixed, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.draw".as_ptr());
            match slot {
                Some(s) => ffi::lua_pushinteger(l, s.into()),
                None => ffi::lua_pushnil(l),
            }
            ffi::lua_createtable(l, locals.len() as _, 0);
            for (i, &id) in locals.iter().enumerate() {
                ffi::lua_pushinteger(l, id.into());
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
            ffi::lua_pushinteger(l, View::RECT_LIMIT as _);
            // The owner is boxed for the entire VM lifetime. No stack borrow
            // survives this call, even if Luau aborts inside the wrapper.
            ffi::lua_pushlightuserdata(l, list.cast_mut().cast());
            ffi::lua_pushcclosure(l, record_draw, 1);
            for value in [width, height, screen.size[0], grid_width, grid_height] {
                ffi::lua_pushnumber(l, value.into());
            }
            ffi::lua_pushboolean(l, i32::from(screen.scale == Scale::Fit));
            guest_call(l, 10, RESULTS as _);
            let layout = ffi::lua_tointeger(l, -1);
            shared = layout == 1;
            tiled = layout == 2;
            ffi::lua_pop(l, 1);
            let number = |i: usize| {
                ffi::lua_rawgeti(l, -1, (i + 1) as _);
                let value = ffi::lua_tonumber(l, -1) as f32;
                ffi::lua_pop(l, 1);
                value
            };
            if ffi::lua_isnil(l, -1) == 0 {
                let lights = lights.insert(ax_graphics::Lights::default());
                ffi::lua_rawgetfield(l, -1, c"sky".as_ptr());
                if ffi::lua_isnil(l, -1) == 0 {
                    let rgb =
                        glam::Vec3::from(ax_graphics::Draw::rgb24(number(2) as u32)) * number(3);
                    lights.sky(number(0) as usize, number(1), rgb);
                }
                ffi::lua_pop(l, 1);
                ffi::lua_rawgeti(l, -1, 0);
                let count = ffi::lua_tointeger(l, -1) as usize;
                ffi::lua_pop(l, 1);
                reserve_rows(l, &mut available, &mut local_lights, count);
                for i in 1..=ffi::lua_objlen(l, -1) {
                    ffi::lua_rawgeti(l, -1, i as _);
                    let [x, y, z, color, intensity]: [f32; View::LIGHT_FIELDS] =
                        std::array::from_fn(number);
                    let direction = glam::Vec3::new(x, y, z);
                    let rgb = glam::Vec3::from(ax_graphics::Draw::rgb24(color as u32)) * intensity;
                    let fields = ffi::lua_objlen(l, -1);
                    if fields >= View::LOCAL_LIGHT_FIELDS {
                        if fields > View::LOCAL_LIGHT_FIELDS {
                            let layer = number(View::LOCAL_LIGHT_FIELDS) as usize - 1;
                            shadows[layer] =
                                Some(ax_graphics::ShadowLight::Spot(local_lights.len()));
                        }
                        let source = glam::Vec3::new(number(5), number(6), number(7));
                        local_lights.push(ax_graphics::LocalLight::new(
                            source,
                            number(8),
                            rgb,
                            direction,
                            number(9),
                            number(10),
                        ));
                    } else if direction == glam::Vec3::ZERO {
                        lights.add_ambient(rgb);
                    } else {
                        let Some(sun) = lights.add_directional(direction, rgb) else {
                            ffi::lua_error(l);
                        };
                        if fields > View::LIGHT_FIELDS {
                            let layer = number(View::LIGHT_FIELDS) as usize - 1;
                            shadows[layer] = Some(ax_graphics::ShadowLight::Directional(sun));
                        }
                    }
                    ffi::lua_pop(l, 1);
                }
            }
            ffi::lua_pop(l, 1);
            if ffi::lua_isnil(l, -1) == 0 {
                camera = Some(std::array::from_fn(number));
            }
            ffi::lua_pop(l, 1);
            if ffi::lua_isnil(l, -2) == 0 {
                canvas = Some([
                    ffi::lua_tonumber(l, -2) as u32,
                    ffi::lua_tonumber(l, -1) as u32,
                ]);
            }
            ffi::lua_pop(l, 2);
            let count = ffi::lua_tointeger(l, -1) as usize;
            ffi::lua_pop(l, 1);
            let list = &*list;
            // The host rows and the final expanded draws coexist during transfer.
            // Count the full capacity of each against the view reservation.
            submitted = list.meshes.take();
            if submitted.capacity() > available / size_of::<MeshDraw>() {
                ffi::lua_error(l);
            }
            available -= submitted.capacity() * size_of::<MeshDraw>();
            let (len, capacity) = list.hud.usage();
            if count != len || capacity > available / size_of::<Quad>() {
                ffi::lua_error(l);
            }
            available -= capacity * size_of::<Quad>();
            let effects = list.effects.borrow().bytes();
            if effects > available {
                ffi::lua_error(l);
            }
            available -= effects;
            // The wrapper preserves submission order across simple meshes,
            // placements and ax.model pose buffers.
            ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
            ffi::lua_rawgeti(l, -1, 0);
            let total = ffi::lua_tointeger(l, -1) as usize;
            ffi::lua_pop(l, 1);
            reserve_rows(l, &mut available, &mut meshes, total);
            ffi::lua_rawgeti(l, -1, -1);
            let joint_count = ffi::lua_tointeger(l, -1) as usize;
            ffi::lua_pop(l, 1);
            reserve_rows(l, &mut available, &mut joints, joint_count);
            // Reuse one parent prefix across all rigid ax.mesh placements.
            // Luau buffers are zeroed and nonmoving, Parent is byte-aligned,
            // and the private mesh list roots the buffer until transfer ends.
            ffi::lua_rawgetfield(l, -1, c"parents".as_ptr());
            let count = ffi::lua_tointeger(l, -1) as usize;
            ffi::lua_pop(l, 1);
            let parents = if count == 0 {
                &mut [][..]
            } else {
                let data = ffi::lua_newbuffer(l, count * size_of::<models::Parent>());
                ffi::lua_rawsetfield(l, -2, c"parents".as_ptr());
                std::slice::from_raw_parts_mut(data.cast::<models::Parent>(), count)
            };
            for i in 1..=ffi::lua_objlen(l, -1) {
                let kind = ffi::lua_rawgeti(l, -1, i as _);
                if kind == ffi::LUA_TBUFFER {
                    // Unmodified rigid ax.model carries only its node placements.
                    models::append(l, imported(0), &mut meshes, total);
                    ffi::lua_pop(l, 1);
                    continue;
                }
                if kind == ffi::LUA_TTABLE {
                    ffi::lua_rawgetfield(l, -1, c"row".as_ptr());
                }
                let id = ffi::lua_tointeger(l, -1) as usize;
                let Some(mut draw) = submitted.get(id).copied() else {
                    ffi::lua_error(l);
                };
                ffi::lua_pop(l, 1);
                if kind == ffi::LUA_TNUMBER {
                    if meshes.len() >= total {
                        ffi::lua_error(l);
                    }
                    meshes.push(draw);
                    continue;
                }
                if ffi::lua_rawgetfield(l, -1, c"pose".as_ptr()) == ffi::LUA_TBUFFER {
                    let mut bytes = 0;
                    let p = ffi::lua_tobuffer(l, -1, &mut bytes).cast::<[f32; 16]>();
                    let start = joints.len();
                    let count = bytes / size_of::<[f32; 16]>();
                    if !bytes.is_multiple_of(size_of::<[f32; 16]>()) || count > joint_count - start
                    {
                        ffi::lua_error(l);
                    }
                    for k in 0..count {
                        joints.push(p.add(k).read_unaligned());
                    }
                    draw.motion = Motion::Joints {
                        start: start as _,
                        count: count as _,
                    };
                    ffi::lua_rawgetfield(l, -2, c"flags".as_ptr());
                    draw.surface.flags = ffi::lua_tointeger(l, -1) as u32;
                    ffi::lua_pop(l, 1);
                }
                ffi::lua_pop(l, 1);
                let start = meshes.len();
                match ffi::lua_rawgetfield(l, -1, c"parts".as_ptr()) {
                    ffi::LUA_TBUFFER => models::append(l, draw, &mut meshes, total),
                    ffi::LUA_TTABLE => {
                        let rest = &directory.as_ref().expect("prepared model").rest;
                        models::append_rest(l, draw, rest, parents, &mut meshes, total);
                    }
                    ffi::LUA_TNIL if meshes.len() < total => meshes.push(draw),
                    ffi::LUA_TNUMBER => {
                        // Expand one placement. Each primitive keeps its imported paint.
                        let parts = ffi::lua_tointeger(l, -1) as usize;
                        if parts > total - meshes.len() {
                            ffi::lua_error(l);
                        }
                        if ffi::lua_rawgetfield(l, -2, c"links".as_ptr()) == ffi::LUA_TNUMBER {
                            let offset = ffi::lua_tointeger(l, -1) as usize;
                            let table = directory.as_ref().expect("model table");
                            for part in table.linked_parts(offset, parts) {
                                meshes.push(MeshDraw {
                                    asset: draw.asset + part,
                                    ..draw
                                });
                            }
                        } else {
                            for asset in draw.asset..draw.asset + parts {
                                meshes.push(MeshDraw { asset, ..draw });
                            }
                        }
                        ffi::lua_pop(l, 1);
                    }
                    _ => ffi::lua_error(l),
                }
                ffi::lua_pop(l, 1);
                // Rigid ranges and skin placements now share the same primitive keys.
                if ffi::lua_rawgetfield(l, -1, c"materials".as_ptr()) == ffi::LUA_TTABLE {
                    let offset = (ffi::lua_rawgeti(l, -1, 0) == ffi::LUA_TNUMBER)
                        .then(|| ffi::lua_tointeger(l, -1) as usize);
                    ffi::lua_pop(l, 1);
                    for part in &mut meshes[start..] {
                        // A single inline skin has one implicit material slot.
                        let slot = offset.map_or(1, |offset| {
                            directory
                                .as_ref()
                                .expect("model table")
                                .material_slot(offset, part.asset - draw.asset)
                        });
                        if slot == 0 {
                            continue;
                        }
                        if ffi::lua_rawgeti(l, -1, slot as _) == ffi::LUA_TTABLE {
                            const { assert!(super::Game::DRAW_WORK <= u16::MAX as u32) };
                            part.factors = Some(super::MaterialFactors {
                                tint: number(0) as u32,
                                emission_scale: number(1),
                                shader: (number(2) as u16).checked_sub(1),
                            });
                        }
                        ffi::lua_pop(l, 1);
                    }
                }
                ffi::lua_pop(l, 1);
                // Look up finishes only after expansion and named edits, which
                // address the original primitive even for a linked rig.
                if let Some(remap) = &remap {
                    if ffi::lua_rawgetfield(l, -1, c"material".as_ptr()) == ffi::LUA_TNUMBER {
                        let offset = ffi::lua_tointeger(l, -1) as usize;
                        for part in &mut meshes[start..] {
                            part.asset = remap.parts[offset + (part.asset - draw.asset)] as usize;
                        }
                    }
                    ffi::lua_pop(l, 1);
                }
                ffi::lua_pop(l, 1);
            }
            if meshes.len() != total || joints.len() != joint_count {
                ffi::lua_error(l);
            }
            ffi::lua_pop(l, 1);
            let count = draw_rows(l, &mut available, &mut rects);
            if count > View::RECT_LIMIT {
                ffi::lua_error(l);
            }
            for i in 1..=count {
                ffi::lua_rawgeti(l, -1, i as _);
                let mut rect = [0; View::RECT_FIELDS];
                for (j, value) in rect.iter_mut().enumerate() {
                    ffi::lua_rawgeti(l, -1, (j + 1) as _);
                    *value = ffi::lua_tonumber(l, -1) as i32;
                    ffi::lua_pop(l, 1);
                }
                ffi::lua_pop(l, 1);
                rects.push(rect);
            }
        });
        // A failed callback may have recorded rows before it stopped.
        self.paint.meshes.take();
        let fog = self.paint.fog.take();
        let effects = self.paint.effects.take();
        let (hud, canvas_start, uniform_canvas, mouse_mode) = self.paint.hud.take();
        let layout = if tiled { grid } else { split };
        let painted = match painted {
            Ok(()) if !shared && !layout.fits(screen.size) => Err(Fault::TargetSize),
            // Local cameras must agree on who owns each pixel. Check this
            // before marking the current view complete in the receipt.
            Ok(()) if previous.first().is_some_and(|first| first.grid != tiled) => {
                if let Some(capture) = &self.diagnostics {
                    capture.layout_mismatch();
                }
                Err(Fault::Guest("draw", None))
            }
            other => other,
        };
        if let Some(capture) = &self.diagnostics {
            capture.finish_view(self.meter.remaining(), painted.is_ok());
        }
        painted?;
        Ok(View {
            mouse_mode,
            work_units: Game::DRAW_WORK - self.meter.remaining(),
            camera,
            fog,
            lights,
            local_lights,
            shadows,
            slot: if shared { None } else { slot },
            shared,
            grid: tiled,
            rects,
            meshes,
            joints,
            canvas,
            canvas_start,
            uniform_canvas,
            hud,
            effects,
        })
    }

    pub(super) fn update(
        &mut self,
        inputs: &[Sample],
        sounds: &mut Vec<Sound>,
        saves: &mut SaveRow,
    ) -> Result<Option<Outcome>, Fault> {
        let mut outcome = None;
        let mut copied = Ok(());
        // Prepay one complete sample per slot even when only buttons are read.
        let bytes = self.run_update(36 * inputs.len() as u32, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.update".as_ptr());
            // Keep the canonical rows in the VM. No pointer into the host's
            // input list survives a callback or enters a rollback image.
            let rows = ffi::lua_newbuffer(l, inputs.len() * Sample::BYTE_LEN)
                .cast::<[u8; Sample::BYTE_LEN]>();
            for (i, sample) in inputs.iter().enumerate() {
                rows.add(i).write(sample.to_le_bytes());
            }
            ffi::lua_pushinteger(l, inputs.len() as _);
            guest_call(l, 2, 3);
            if ffi::lua_type(l, -1) != ffi::LUA_TNIL {
                copied = copy_saves(l, inputs.len(), saves);
                if copied.is_err() {
                    return;
                }
            }
            ffi::lua_pop(l, 1);
            if ffi::lua_type(l, -1) != ffi::LUA_TNIL {
                let count = ffi::lua_objlen(l, -1);
                let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
                if meter.charge((count * (1 + Sound::FIELDS)) as u32).is_err() {
                    ffi::lua_pushnil(l);
                    ffi::lua_error(l);
                }
                sounds.reserve_exact(count);
                for i in 1..=count {
                    ffi::lua_rawgeti(l, -1, i as _);
                    let slots = ffi::lua_objlen(l, -1).saturating_sub(Sound::FIELDS);
                    if slots != 0 && meter.charge(slots as u32).is_err() {
                        ffi::lua_pushnil(l);
                        ffi::lua_error(l);
                    }
                    sounds.push(Sound::from_row(slots, |field| {
                        ffi::lua_rawgeti(l, -1, (field + 1) as _);
                        let value = ffi::lua_tonumber(l, -1);
                        ffi::lua_pop(l, 1);
                        value
                    }));
                    ffi::lua_pop(l, 1);
                }
            }
            ffi::lua_pop(l, 1);
            if ffi::lua_type(l, -1) != ffi::LUA_TNIL {
                outcome = Some(read_outcome(l));
            }
        })?;
        copied?;
        if let Some(bytes) = bytes
            && let Some(capture) = &self.diagnostics
        {
            capture.record_update_luau(bytes);
        }
        Ok(outcome)
    }
}

// Only authority.luau can construct this sparse table. Walk in slot order
// and copy the final string once, including embedded zeroes and empty strings.
unsafe fn copy_saves(l: State, slots: usize, row: &mut SaveRow) -> Result<(), Fault> {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        let memory = |_| Fault::Host("save history allocation failed".into());
        row.requests.try_reserve_exact(slots).map_err(memory)?;
        for slot in 1..=slots {
            ffi::lua_rawgeti(l, -1, slot as _);
            let bytes = match ffi::lua_type(l, -1) {
                ffi::LUA_TNIL => {
                    ffi::lua_pop(l, 1);
                    continue;
                }
                ffi::LUA_TBOOLEAN => None,
                ffi::LUA_TSTRING => {
                    let mut len = 0;
                    let raw = ffi::lua_tolstring(l, -1, &mut len);
                    if len > crate::save_slot::SLOT_BYTES {
                        return Err("save outside slot budget".into());
                    }
                    if meter.charge(1 + len.div_ceil(256) as u32).is_err() {
                        ffi::lua_pushnil(l);
                        ffi::lua_error(l);
                    }
                    let mut bytes = Vec::new();
                    bytes.try_reserve_exact(len).map_err(memory)?;
                    bytes.extend_from_slice(std::slice::from_raw_parts(raw.cast(), len));
                    Some(bytes)
                }
                _ => return Err("invalid save request".into()),
            };
            row.requests.push(ConfirmedSave {
                tick: row.tick,
                slot: slot as u8,
                bytes,
            });
            ffi::lua_pop(l, 1);
        }
        Ok(())
    }
}

unsafe fn load(l: State, name: &CStr, bytes: &[u8], env: i32) {
    unsafe {
        if ffi::luau_load(l, name.as_ptr(), bytes.as_ptr().cast(), bytes.len(), env) != 0 {
            ffi::lua_error(l);
        }
    }
}

// Slot 1 holds the visited set on the metered Luau heap. A table may
// already be shallow-frozen before the host reaches its keys or values.
// Each pending item is a table, optionally followed by its resume cursor.
unsafe extern "C-unwind" fn freeze_tree(l: State) -> i32 {
    unsafe {
        let meter = &*(*ffi::lua_callbacks(l)).userdata.cast::<Meter>();
        ffi::lua_createtable(l, 0, 0);
        ffi::lua_insert(l, 1);
        while ffi::lua_gettop(l) > 1 {
            ffi::luaL_checkstack(l, 3, c"freezing game data".as_ptr());
            let mut cursor = 0;
            if ffi::lua_type(l, -1) == ffi::LUA_TNUMBER {
                cursor = ffi::lua_tointeger(l, -1) as i32;
                ffi::lua_pop(l, 1);
            } else {
                ffi::lua_pushvalue(l, -1);
                ffi::lua_rawget(l, 1);
                let seen = ffi::lua_toboolean(l, -1) != 0;
                ffi::lua_pop(l, 1);
                if seen {
                    ffi::lua_pop(l, 1);
                    continue;
                }
                ffi::lua_pushvalue(l, -1);
                ffi::lua_pushboolean(l, 1);
                ffi::lua_rawset(l, 1);
                ffi::lua_setreadonly(l, -1, 1);
            }
            loop {
                // One unit per entry and one terminal step per new table.
                if meter.charge(1).is_err() {
                    ffi::lua_pushnil(l);
                    ffi::lua_error(l);
                }
                cursor = ffi::lua_rawiter(l, -1, cursor);
                if cursor < 0 {
                    ffi::lua_pop(l, 1);
                    break;
                }
                let key = ffi::lua_type(l, -2) == ffi::LUA_TTABLE;
                let value = ffi::lua_type(l, -1) == ffi::LUA_TTABLE;
                if !key && !value {
                    ffi::lua_pop(l, 2);
                    continue;
                }
                // Resume the parent after both child tables have been visited.
                ffi::lua_pushinteger(l, cursor.into());
                ffi::lua_insert(l, -3);
                if !key {
                    ffi::lua_remove(l, -2);
                } else if !value {
                    ffi::lua_pop(l, 1);
                }
                break;
            }
        }
        0
    }
}

// Only the trusted update wrapper holds this callback and its private buffer.
// The slot and button are checked before crossing into Rust.
unsafe extern "C-unwind" fn read_input(l: State) -> i32 {
    unsafe {
        let mut len = 0;
        let raw = ffi::luaL_checkbuffer(l, 1, &mut len);
        let rows = std::slice::from_raw_parts(
            raw.cast::<[u8; Sample::BYTE_LEN]>(),
            len / Sample::BYTE_LEN,
        );
        let slot = ffi::lua_tointeger(l, 2) as usize;
        let sample = Sample::read(&rows[slot - 1]);
        if ffi::lua_gettop(l) == 4 {
            let mask = match ffi::lua_tointeger(l, 4) {
                0 => sample.buttons.held,
                1 => sample.buttons.pressed,
                _ => sample.buttons.released,
            };
            let bit = ffi::lua_tointeger(l, 3) - 1;
            ffi::lua_pushboolean(l, ((mask >> bit) & 1) as _);
            return 1;
        }
        ffi::lua_createtable(l, 0, 9);
        // A Luau number cannot represent every u64. Send exact low/high u32 words.
        ffi::lua_createtable(l, 0, 3);
        for (key, mask) in [
            (c"held", sample.buttons.held),
            (c"pressed", sample.buttons.pressed),
            (c"released", sample.buttons.released),
        ] {
            push_pair(l, [mask as u32, (mask >> 32) as u32]);
            ffi::lua_rawsetfield(l, -2, key.as_ptr());
        }
        ffi::lua_setreadonly(l, -1, 1);
        ffi::lua_rawsetfield(l, -2, c"buttons".as_ptr());
        push_pair(l, sample.scalars);
        ffi::lua_rawsetfield(l, -2, c"scalars".as_ptr());
        for (key, pairs) in [(c"vectors", sample.vectors), (c"deltas", sample.deltas)] {
            ffi::lua_createtable(l, pairs.len() as i32, 0);
            for (j, pair) in pairs.into_iter().enumerate() {
                push_pair(l, pair);
                ffi::lua_rawseti(l, -2, (j + 1) as _);
            }
            ffi::lua_setreadonly(l, -1, 1);
            ffi::lua_rawsetfield(l, -2, key.as_ptr());
        }

        // Keep the original low-byte, axis and motion fixture fields unchanged.
        int_field(l, c"held", i32::from(sample.buttons.held as u8));
        int_field(l, c"axis", sample.vectors[0][0].into());
        int_field(l, c"pressed", i32::from(sample.buttons.pressed as u8));
        int_field(l, c"released", i32::from(sample.buttons.released as u8));
        push_pair(l, sample.deltas[0]);
        ffi::lua_rawsetfield(l, -2, c"motion".as_ptr());
        ffi::lua_setreadonly(l, -1, 1);
        1
    }
}

unsafe fn push_pair(l: State, pair: [impl Into<f64> + Copy; 2]) {
    unsafe {
        ffi::lua_createtable(l, 2, 0);
        for (i, value) in pair.into_iter().enumerate() {
            ffi::lua_pushnumber(l, value.into());
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
        ffi::lua_setreadonly(l, -1, 1);
    }
}

unsafe fn int_field(l: State, key: &CStr, value: i32) {
    unsafe {
        ffi::lua_pushinteger(l, value.into());
        ffi::lua_rawsetfield(l, -2, key.as_ptr());
    }
}

// The scene scan reserved the cost of writing these scalar fields. Freeze each
// table as we finish it so load never walks the same records again in Luau.
unsafe fn push_scene(l: State, scene: &Scene<'_>, rom: Option<&crate::cartridge::Rom<'_>>) {
    unsafe {
        let text = |s: &str| {
            ffi::lua_pushlstring(l, s.as_ptr().cast(), s.len());
        };
        ffi::lua_newtable(l);
        scene.visit(|record| {
            text(record.id);
            ffi::lua_createtable(l, 0, 5);
            text(record.id);
            ffi::lua_rawsetfield(l, -2, c"id".as_ptr());
            text(record.kind);
            ffi::lua_rawsetfield(l, -2, c"kind".as_ptr());
            if !record.mesh.is_empty() {
                text(record.mesh);
                ffi::lua_rawsetfield(l, -2, c"mesh".as_ptr());
            }
            if let Some(c) = record.shape {
                ffi::lua_createtable(l, 0, 6);
                text(c.shape.kind.name());
                ffi::lua_rawsetfield(l, -2, c"kind".as_ptr());
                for (name, n) in [
                    (c"id", c.shape.id),
                    (c"category", c.shape.category),
                    (c"parts", c.shape.count),
                ] {
                    ffi::lua_pushnumber(l, n.into());
                    ffi::lua_rawsetfield(l, -2, name.as_ptr());
                }
                for (name, xyz) in [(c"min", c.bounds.mins), (c"max", c.bounds.maxs)] {
                    ffi::lua_createtable(l, 3, 0);
                    for (i, v) in xyz.to_array().into_iter().enumerate() {
                        ffi::lua_pushnumber(l, v.into());
                        ffi::lua_rawseti(l, -2, (i + 1) as _);
                    }
                    ffi::lua_setreadonly(l, -1, 1);
                    ffi::lua_rawsetfield(l, -2, name.as_ptr());
                }
                ffi::lua_setreadonly(l, -1, 1);
                // Key by the frozen table itself. Copies cannot pick an
                // offset, and rollback restores the same identity.
                ffi::lua_pushvalue(l, -1);
                ffi::lua_pushinteger(l, c.offset as _);
                ffi::lua_rawset(l, ffi::LUA_REGISTRYINDEX);
                ffi::lua_rawsetfield(l, -2, c"shape".as_ptr());
            }
            if let Some(binding) = rom.and_then(|rom| rom.binding(record.ordinal)) {
                // Use the exact frozen table as the key in this asset's private
                // catalog. Game may inspect the IDs, never pick a draw index.
                text(record.mesh);
                ffi::lua_rawget(l, -5); // assets, records, id, record, asset
                ffi::lua_createtable(l, 0, binding.slots().len() as _);
                let mut size = [0; 2];
                for (slot, id, extent) in binding.slots() {
                    text(id);
                    ffi::lua_rawseti(l, -2, slot as _);
                    size = extent; // source rectangles only apply to a single primitive
                }
                ffi::lua_setreadonly(l, -1, 1);
                ffi::lua_pushvalue(l, -1);
                ffi::lua_rawsetfield(l, -4, c"material".as_ptr());
                ffi::lua_createtable(l, 3, 0);
                for (i, n) in [binding.offset(), size[0], size[1]].into_iter().enumerate() {
                    ffi::lua_pushinteger(l, n as _);
                    ffi::lua_rawseti(l, -2, (i + 1) as _);
                }
                ffi::lua_rawset(l, -3);
                ffi::lua_pop(l, 1);
            }
            ffi::lua_createtable(l, 12, 0);
            for (i, n) in record.world.into_iter().enumerate() {
                ffi::lua_pushnumber(l, n.into());
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
            ffi::lua_setreadonly(l, -1, 1);
            ffi::lua_rawsetfield(l, -2, c"world".as_ptr());
            ffi::lua_createtable(l, 0, record.properties.len() as _);
            for &(name, value) in record.properties {
                text(name);
                match value {
                    Property::Number(n) => ffi::lua_pushnumber(l, n),
                    Property::Text(s) => text(s),
                }
                ffi::lua_rawset(l, -3);
            }
            ffi::lua_setreadonly(l, -1, 1);
            ffi::lua_rawsetfield(l, -2, c"properties".as_ptr());
            ffi::lua_setreadonly(l, -1, 1);
            ffi::lua_rawset(l, -3);
        });
        ffi::lua_setreadonly(l, -1, 1);
    }
}

unsafe fn push_context(l: State, ctx: &Context, starts: &[Option<(u32, &[u8])>]) {
    unsafe {
        let players = ctx.teams.len() as i32;
        ffi::lua_createtable(l, 0, 8);
        int_field(l, c"player_count", players);
        int_field(l, c"version", ctx.version.into());
        int_field(l, c"seed", ctx.seed.into());
        ffi::lua_pushlstring(l, ctx.mode.as_ptr().cast(), ctx.mode.len());
        ffi::lua_rawsetfield(l, -2, c"mode".as_ptr());
        ffi::lua_createtable(l, players, 0);
        for slot in 1..=players {
            ffi::lua_pushinteger(l, slot.into());
            ffi::lua_rawseti(l, -2, slot.into());
        }
        ffi::lua_rawsetfield(l, -2, c"slots".as_ptr());
        ffi::lua_createtable(l, players, 0);
        for (i, team) in ctx.teams.iter().enumerate() {
            if let Some(team) = team {
                ffi::lua_pushinteger(l, (*team).into());
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
        }
        ffi::lua_rawsetfield(l, -2, c"teams".as_ptr());
        ffi::lua_createtable(l, players, 0);
        for (i, start) in starts.iter().enumerate() {
            if let Some((_, bytes)) = start {
                ffi::lua_pushlstring(l, bytes.as_ptr().cast(), bytes.len());
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
        }
        ffi::lua_rawsetfield(l, -2, c"starting_saves".as_ptr());
        ffi::lua_createtable(l, 0, ctx.params.len() as i32);
        for (key, value) in &ctx.params {
            ffi::lua_pushlstring(l, key.as_ptr().cast(), key.len());
            ffi::lua_pushinteger(l, (*value).into());
            ffi::lua_rawset(l, -3);
        }
        ffi::lua_rawsetfield(l, -2, c"params".as_ptr());
    }
}

// The trusted wrapper validates and copies this record before it reaches Rust.
unsafe fn read_outcome(l: State) -> Outcome {
    unsafe {
        ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
        ffi::lua_rawgetfield(l, -1, c"kind".as_ptr());
        ffi::luaL_checktype(l, -1, ffi::LUA_TSTRING);
        let mut len = 0;
        let p = ffi::lua_tolstring(l, -1, &mut len);
        let kind = match std::slice::from_raw_parts(p.cast(), len) {
            b"draw" => OutcomeKind::Draw,
            b"winners" => OutcomeKind::Winners,
            b"scores" => OutcomeKind::Scores,
            b"ranks" => OutcomeKind::Ranks,
            _ => ffi::luaL_error(l, c"invalid outcome kind".as_ptr()),
        };
        ffi::lua_pop(l, 1);
        ffi::lua_rawgetfield(l, -1, c"teams".as_ptr());
        ffi::luaL_checktype(l, -1, ffi::LUA_TBOOLEAN);
        let teams = ffi::lua_toboolean(l, -1) != 0;
        ffi::lua_pop(l, 1);
        ffi::lua_rawgetfield(l, -1, c"values".as_ptr());
        ffi::luaL_checktype(l, -1, ffi::LUA_TTABLE);
        let mut values = BTreeMap::new();
        ffi::lua_pushnil(l);
        while ffi::lua_next(l, -2) != 0 {
            values.insert(
                ffi::lua_tonumber(l, -2) as u8,
                ffi::lua_tonumber(l, -1) as i32,
            );
            ffi::lua_pop(l, 1);
        }
        Outcome {
            kind,
            teams,
            values,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_faults_follow_restores_without_changing_successful_allocations() -> Result<(), String>
    {
        crate::ax_compile_worker();
        let context = Context {
            version: 1,
            mode: "test".into(),
            teams: vec![None],
            seed: 0,
            params: BTreeMap::new(),
        };
        let source = r#"local n = 0
return {
    init = function() n = 1 end,
    update = function() n += 1 end,
    draw = function()
        if n > 1 then error('[string "game"]:99: bad pose', 0) end
    end
}"#;
        let diagnostics = Diagnostics::default();
        let mut local = Vm::new(
            source,
            &context,
            None,
            None,
            Some(diagnostics.clone()),
            &[],
            0,
        )?;
        let mut ordinary = Vm::new(source, &context, None, None, None, &[], 0)?;
        let initial = local.save();
        for vm in [&mut local, &mut ordinary] {
            vm.draw(None, &[], Screen::HEADLESS, &[])?;
            vm.update(
                &[Sample::default()],
                &mut Vec::new(),
                &mut SaveRow::default(),
            )?;
        }
        assert_eq!(local.requested_bytes(), ordinary.requested_bytes());
        assert!(diagnostics.take().is_none());
        for _ in 0..2 {
            assert!(matches!(
                local.draw(None, &[], Screen::HEADLESS, &[]),
                Err(Fault::Guest("draw", None))
            ));
            assert_eq!(diagnostics.take(), Some((Some(6), "bad pose".into())));
            local.restore(&initial)?;
            local.draw(None, &[], Screen::HEADLESS, &[])?;
            assert!(diagnostics.take().is_none());
            local.update(
                &[Sample::default()],
                &mut Vec::new(),
                &mut SaveRow::default(),
            )?;
        }
        Ok(())
    }

    #[test]
    fn startup_carries_the_installed_charge_through_each_boundary() {
        crate::ax_compile_worker();
        let context = Context {
            version: 1,
            mode: "test".into(),
            teams: vec![None],
            seed: 0,
            params: BTreeMap::new(),
        };
        // Inject just the debit at the VM boundary, without generating millions
        // of units of artwork to leave a small known balance.
        let launch = |source: &str, available: u32| {
            let capture = Diagnostics::default();
            let result = Vm::new(
                source,
                &context,
                None,
                None,
                Some(capture.clone()),
                &[],
                Game::STARTUP_WORK - available,
            );
            let load = serde_json::to_value(capture.load_usage().unwrap()).unwrap();
            let cause = capture.take().map(|(_, detail)| detail).unwrap_or_default();
            assert!(cause.len() <= 252 && !cause.chars().any(char::is_control));
            (result, load, cause)
        };
        let (result, load, cause) = launch("error('guest executed')", 2);
        assert!(matches!(
            result,
            Err(Fault::Guest("load", Some(Stop::Work)))
        ));
        assert!(cause.contains("before Game code") && cause.contains("0 for scene records"));
        assert_eq!(load["setup_required"], 3);
        assert_eq!(load["setup_work"], 0);
        assert_eq!(load["remaining_work"], 2);
        assert!(load.get("module_work").is_none() && load.get("heap_peak_bytes").is_none());

        let source = "for i=1,8 do end; local function f() end; return {
            init=function() for i=1,12 do end end, update=f, draw=f}";
        let (baseline, load, _) = launch(source, Game::STARTUP_WORK);
        drop(baseline.unwrap());
        let units = |key: &str| load[key].as_u64().unwrap() as u32;
        let (setup, module, init) = (
            units("setup_work"),
            units("module_work"),
            units("init_work"),
        );
        let total = setup + module + init;
        assert_eq!(total, units("total_work"));
        for (available, phase) in [
            (setup + module - 1, "load"),
            (setup + module, "init"), // Not even the native reservation fits.
            (setup + module + 1, "init"),
            (total - 1, "init"),
            (total, "ok"),
        ] {
            let (result, load, cause) = launch(source, available);
            assert_eq!(load["total_work"], Game::STARTUP_WORK);
            assert_eq!(load["remaining_work"], 0);
            assert_eq!(load["module_work"], (available - setup).min(module));
            if phase == "load" {
                assert!(load.get("init_work").is_none() && load.get("luau_bytes").is_none());
            } else {
                assert_eq!(load["init_work"], available - setup - module);
            }
            if phase == "ok" {
                assert_eq!(result.unwrap().meter.remaining(), 0);
                assert!(cause.is_empty());
            } else {
                assert!(matches!(result, Err(Fault::Guest(at, Some(Stop::Work))) if at == phase));
                assert!(cause.contains(&Game::STARTUP_WORK.to_string()));
                assert!(cause.contains(&format!("Generation {}", Game::STARTUP_WORK - available)));
                if available == setup + module {
                    assert!(cause.contains("init needs 1"));
                }
            }
        }
    }

    #[test]
    fn native_reservation_can_stop_before_guest_work() -> Result<(), String> {
        crate::ax_compile_worker();
        let context = Context {
            version: 1,
            mode: "test".into(),
            teams: vec![None],
            seed: 0,
            params: BTreeMap::new(),
        };
        let mut vm = Vm::new(
            "local function noop() end; return {init=noop,update=noop,draw=noop}",
            &context,
            None,
            None,
            None,
            &[],
            0,
        )?;
        let balance = vm.meter.remaining();
        vm.protected("load", balance - 1, |_| {})?;
        vm.protected("init", 1, |_| {})?;
        assert_eq!(vm.meter.remaining(), 0);
        for phase in ["load", "init"] {
            assert!(matches!(
                vm.protected(phase, 1, |_| panic!("entered an exhausted dispatch")),
                Err(Fault::Guest(_, Some(Stop::Work)))
            ));
        }
        for (phase, units) in [
            ("observe", 10_000),
            ("update", Game::UPDATE_WORK),
            ("draw", Game::DRAW_WORK),
        ] {
            vm.protected(phase, units, |_| {})?;
            assert_eq!(
                vm.protected(phase, units + 1, |_| panic!(
                    "entered an exhausted dispatch"
                ))
                .map_err(String::from),
                Err(Stop::Work.to_string())
            );
        }
        Ok(())
    }
}
