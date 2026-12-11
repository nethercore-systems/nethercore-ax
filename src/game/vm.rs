//! Same-instance snapshots of a quiescent interpreter. The only pointers outside the
//! arena are immutable native code/data and host hooks whose owners outlive the VM.
#[path = "arena.rs"]
mod arena;

use super::{Context, Outcome, OutcomeKind};
use crate::{
    Sample,
    host::{FIXTURE_WATCHDOG, FIXTURE_WORK, Meter, Stop},
};
use arena::{Arena, allocator};
use mlua::{chunk::Compiler, ffi};
use std::{
    collections::BTreeMap,
    ffi::CStr,
    mem::MaybeUninit,
    ptr,
    rc::{Rc, Weak},
    time::Instant,
};

// ADR 0027 working profile; the reference benchmark chooses its own capacity.
const GAME_HEAP_BYTES: usize = 4 << 20;

type State = *mut ffi::lua_State;

pub(super) struct Image {
    owner: Weak<Arena>,
    bytes: Box<[MaybeUninit<u8>]>,
}

impl Drop for Image {
    fn drop(&mut self) {
        if let Some(arena) = self.owner.upgrade() {
            arena.recycle_image(&mut self.bytes);
        }
    }
}

pub(super) struct Vm {
    l: State,
    arena: Rc<Arena>,
    meter: Box<Meter>,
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
            if meter.interrupt().is_err() {
                ffi::lua_pushnil(l);
                ffi::lua_error(l);
            }
        }
    }
}

impl Vm {
    pub(super) fn new(source: &str, context: &Context) -> Result<Self, String> {
        let compiler = Compiler::new().set_optimization_level(0);
        let compile = |src: &str| compiler.compile(src).map_err(|e| e.to_string());
        let wrapper = compile(include_str!("authority.luau"))?;
        let guest = compile(source)?;
        let arena = Rc::new(Arena::new(GAME_HEAP_BYTES));
        let l = unsafe { ffi::lua_newstate(allocator, Rc::as_ptr(&arena).cast_mut().cast()) };
        if l.is_null() {
            return Err(Stop::Memory.to_string());
        }
        let mut vm = Self {
            l,
            arena,
            meter: Box::default(),
        };
        unsafe {
            // The stable Box outlives lua_close, including after an arena restore.
            // No other application can replace the callbacks or their userdata.
            let hooks = &mut *ffi::lua_callbacks(l);
            hooks.userdata = ptr::from_ref(&*vm.meter).cast_mut().cast();
            hooks.interrupt = Some(interrupt);
        }
        vm.run(
            (context.teams.len() * 2 + context.params.len()) as u32,
            |l| unsafe {
                ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
                for open in [
                    ffi::luaopen_base as ffi::lua_CFunction,
                    ffi::luaopen_math,
                    ffi::luaopen_table,
                ] {
                    ffi::lua_pushcfunction(l, open);
                    ffi::lua_call(l, 0, 0);
                }
                load(l, c"authority", &wrapper, 0);
                ffi::lua_call(l, 0, 1);
                push_context(l, context);
                // Never resolve guest imports against trusted globals, even at load time.
                ffi::lua_newtable(l);
                load(l, c"game", &guest, ffi::lua_gettop(l));
                ffi::lua_remove(l, -2);
                ffi::lua_call(l, 2, 3);
                for key in [c"ax.draw", c"ax.update", c"ax.init"] {
                    ffi::luaL_checktype(l, -1, ffi::LUA_TFUNCTION);
                    ffi::lua_rawsetfield(l, ffi::LUA_REGISTRYINDEX, key.as_ptr());
                }
            },
        )?;
        vm.run(1, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.init".as_ptr());
            ffi::lua_call(l, 0, 0);
        })?;
        Ok(vm)
    }

    fn run<F: FnMut(State)>(&mut self, native_units: u32, mut work: F) -> Result<(), String> {
        unsafe extern "C-unwind" fn invoke<F: FnMut(State)>(l: State) -> i32 {
            unsafe {
                let work = &mut *ffi::lua_tolightuserdata(l, 1).cast::<F>();
                ffi::lua_settop(l, 0);
                work(l);
                ffi::lua_settop(l, 0);
                ffi::lua_gc(l, ffi::LUA_GCCOLLECT, 0);
                ffi::lua_gc(l, ffi::LUA_GCSTOP, 0);
            }
            0
        }
        let deadline = self.meter.begin(FIXTURE_WORK, FIXTURE_WATCHDOG);
        if let Err(reason) = self.meter.charge(native_units) {
            self.meter.end();
            return Err(reason.to_string());
        }
        // cpcall protects even the initial closure/stack allocation, unlike pushing
        // a C closure and then entering pcall. The work borrow is synchronous only.
        let status =
            unsafe { ffi::lua_cpcall(self.l, invoke::<F>, ptr::from_mut(&mut work).cast()) };
        self.meter.end();
        let result = if Instant::now() >= deadline {
            Err(Stop::HostTimeout.to_string())
        } else if let Some(reason) = self.meter.stopped() {
            Err(reason.to_string())
        } else if status == ffi::LUA_ERRMEM {
            Err(Stop::Memory.to_string())
        } else if status != ffi::LUA_OK {
            // Coercing a non-string error object here could allocate outside protection.
            unsafe {
                if ffi::lua_type(self.l, -1) == ffi::LUA_TSTRING {
                    let mut len = 0;
                    let p = ffi::lua_tolstring(self.l, -1, &mut len);
                    let bytes = std::slice::from_raw_parts(p.cast(), len.min(1024));
                    Err(String::from_utf8_lossy(bytes).into_owned())
                } else {
                    Err(format!("Game Luau error {status}"))
                }
            }
        } else {
            Ok(())
        };
        unsafe { ffi::lua_settop(self.l, 0) };
        result
    }

    pub(super) fn save(&self) -> Image {
        Image {
            owner: Rc::downgrade(&self.arena),
            bytes: self.arena.snapshot(),
        }
    }

    pub(super) fn restore(&mut self, image: &Image) -> Result<(), String> {
        if Rc::as_ptr(&self.arena) != image.owner.as_ptr() {
            return Err("incompatible Game checkpoint".into());
        }
        self.arena.restore(&image.bytes);
        Ok(())
    }

    pub(super) fn update(&mut self, inputs: &[Sample]) -> Result<Option<Outcome>, String> {
        let mut outcome = None;
        // Per slot: 35 sample table writes (including nested fields) and one result entry.
        self.run(36 * inputs.len() as u32, |l| unsafe {
            ffi::lua_rawgetfield(l, ffi::LUA_REGISTRYINDEX, c"ax.update".as_ptr());
            ffi::lua_createtable(l, inputs.len() as i32, 0);
            for (i, sample) in inputs.iter().enumerate() {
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
                ffi::lua_rawsetfield(l, -2, c"buttons".as_ptr());
                push_pair(l, sample.scalars);
                ffi::lua_rawsetfield(l, -2, c"scalars".as_ptr());
                for (key, pairs) in [(c"vectors", sample.vectors), (c"deltas", sample.deltas)] {
                    ffi::lua_createtable(l, pairs.len() as i32, 0);
                    for (j, pair) in pairs.into_iter().enumerate() {
                        push_pair(l, pair);
                        ffi::lua_rawseti(l, -2, (j + 1) as _);
                    }
                    ffi::lua_rawsetfield(l, -2, key.as_ptr());
                }

                // Keep the original low-byte, axis and motion fixture fields unchanged.
                int_field(l, c"held", i32::from(sample.buttons.held as u8));
                int_field(l, c"axis", sample.vectors[0][0].into());
                int_field(l, c"pressed", i32::from(sample.buttons.pressed as u8));
                int_field(l, c"released", i32::from(sample.buttons.released as u8));
                push_pair(l, sample.deltas[0]);
                ffi::lua_rawsetfield(l, -2, c"motion".as_ptr());
                ffi::lua_rawseti(l, -2, (i + 1) as _);
            }
            ffi::lua_call(l, 1, 1);
            if ffi::lua_type(l, -1) != ffi::LUA_TNIL {
                outcome = Some(read_outcome(l));
            }
        })?;
        Ok(outcome)
    }
}

unsafe fn load(l: State, name: &CStr, bytes: &[u8], env: i32) {
    unsafe {
        if ffi::luau_load(l, name.as_ptr(), bytes.as_ptr().cast(), bytes.len(), env) != 0 {
            ffi::lua_error(l);
        }
    }
}

unsafe fn push_pair(l: State, pair: [impl Into<f64> + Copy; 2]) {
    unsafe {
        ffi::lua_createtable(l, 2, 0);
        for (i, value) in pair.into_iter().enumerate() {
            ffi::lua_pushnumber(l, value.into());
            ffi::lua_rawseti(l, -2, (i + 1) as _);
        }
    }
}

unsafe fn int_field(l: State, key: &CStr, value: i32) {
    unsafe {
        ffi::lua_pushinteger(l, value.into());
        ffi::lua_rawsetfield(l, -2, key.as_ptr());
    }
}

unsafe fn push_context(l: State, ctx: &Context) {
    unsafe {
        let players = ctx.teams.len() as i32;
        ffi::lua_createtable(l, 0, 7);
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
    fn native_reservation_can_stop_before_guest_work() -> Result<(), String> {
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
        )?;
        vm.run(FIXTURE_WORK, |_| {})?;
        assert_eq!(
            vm.run(FIXTURE_WORK + 1, |_| panic!(
                "entered an exhausted dispatch"
            )),
            Err(Stop::Work.to_string())
        );
        Ok(())
    }
}
