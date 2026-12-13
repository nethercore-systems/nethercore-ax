//! Same-instance reference checkpoint of a single, built-in, bounded Luau fixture.
#[path = "../../src/game/arena.rs"]
mod arena;
mod bursts;
mod correction;
#[path = "../../tests/support/link.rs"]
mod link;
mod matrix;
use arena::{Arena, allocator};
use ax_bench::input::{Action, ActionKind, ActionSchema};
use mlua::{chunk::Compiler, ffi};
use std::{
    ffi::CStr,
    hint::black_box,
    mem::MaybeUninit,
    rc::{Rc, Weak},
    time::Instant,
};

fn input_schema() -> ActionSchema {
    ActionSchema::new(&[Action {
        name: "move",
        kind: ActionKind::Vector,
    }])
    .unwrap()
}

const CAPACITY: usize = 2 << 20;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
struct Snapshot {
    owner: Weak<Arena>,
    seed: u16,
    image: Box<[MaybeUninit<u8>]>,
}
impl Drop for Snapshot {
    fn drop(&mut self) {
        if let Some(arena) = self.owner.upgrade() {
            arena.recycle_image(&mut self.image);
        }
    }
}
struct Game {
    l: *mut ffi::lua_State,
    arena: Rc<Arena>,
    seed: u16,
}
impl Drop for Game {
    fn drop(&mut self) {
        // All VM allocations still belong to the live arena at this point.
        unsafe { ffi::lua_close(self.l) };
    }
}
impl Game {
    fn start(seed: u16) -> Result<Self> {
        Self::fixture(seed, CAPACITY, include_str!("cart.luau"), None)
    }
    fn fixture(
        seed: u16,
        capacity: usize,
        source: &str,
        library: Option<(&CStr, ffi::lua_CFunction)>,
    ) -> Result<Self> {
        let code = Compiler::new().set_optimization_level(0).compile(source)?;
        let arena = Rc::new(Arena::new(capacity));
        let l = unsafe { ffi::lua_newstate(allocator, Rc::as_ptr(&arena).cast_mut().cast()) };
        if l.is_null() {
            return Err("VM allocation failed".into());
        }
        let mut game = Self { l, arena, seed };
        // Only immutable native math functions and the VM's own RNG. No mlua handles,
        // Rust userdata, tasks, JIT code or process resources may survive a boundary.
        unsafe {
            if let Some((name, open)) = library {
                ffi::lua_pushcfunction(l, ffi::luaopen_base);
                game.checked(ffi::lua_pcall(l, 0, 0, 0))?;
                ffi::lua_pushcfunction(l, open);
                game.checked(ffi::lua_pcall(l, 0, 1, 0))?;
                ffi::lua_setglobal(l, name.as_ptr());
            }
            ffi::lua_pushcfunction(l, ffi::luaopen_math);
            game.checked(ffi::lua_pcall(l, 0, 1, 0))?;
            ffi::lua_setglobal(l, c"math".as_ptr());
            game.checked(ffi::luau_load(
                l,
                c"checkpoint".as_ptr(),
                code.as_ptr().cast(),
                code.len(),
                0,
            ))?;
            game.checked(ffi::lua_pcall(l, 0, 0, 0))?;
        }
        game.call::<0>(c"init", Some(i32::from(seed)))?;
        Ok(game)
    }
    fn checked(&self, status: i32) -> Result<()> {
        if status == 0 {
            return Ok(());
        }
        if status == ffi::LUA_ERRMEM {
            return Err(std::io::Error::from(std::io::ErrorKind::OutOfMemory).into());
        }
        // Only read strings: coercing other error objects can allocate outside pcall.
        unsafe {
            if ffi::lua_type(self.l, -1) == ffi::LUA_TSTRING {
                let mut len = 0;
                let p = ffi::lua_tolstring(self.l, -1, &mut len);
                let bytes = std::slice::from_raw_parts(p.cast(), len.min(1024));
                return Err(
                    format!("checkpoint fixture: {}", String::from_utf8_lossy(bytes)).into(),
                );
            }
        }
        Err(format!("checkpoint fixture: Luau error {status}").into())
    }
    fn call<const N: usize>(&mut self, name: &CStr, arg: Option<i32>) -> Result<[i32; N]> {
        let l = self.l;
        unsafe {
            assert_eq!(ffi::lua_gettop(l), 0);
            ffi::lua_getglobal(l, name.as_ptr());
            if let Some(input) = arg {
                ffi::lua_pushinteger(l, input.into());
            }
            self.checked(ffi::lua_pcall(l, i32::from(arg.is_some()), N as i32, 0))?;
            let mut result = [0; N];
            for (i, dst) in result.iter_mut().enumerate() {
                let idx = i as i32 + 1;
                if ffi::lua_type(l, idx) != ffi::LUA_TNUMBER {
                    return Err("non-numeric observation".into());
                }
                let n = ffi::lua_tonumber(l, idx);
                let v = n as i32;
                if n != f64::from(v) {
                    return Err("out of range observation".into());
                }
                *dst = v;
            }
            ffi::lua_settop(l, 0);
            Ok(result)
        }
    }
    fn step(&mut self, input: i32) -> Result<[i32; 8]> {
        self.call::<0>(c"update", Some(input))?;
        unsafe {
            ffi::lua_gc(self.l, ffi::LUA_GCCOLLECT, 0);
        }
        self.call(c"observe", None)
    }
    fn save(&self) -> Snapshot {
        assert_eq!(unsafe { ffi::lua_gettop(self.l) }, 0);
        Snapshot {
            owner: Rc::downgrade(&self.arena),
            seed: self.seed,
            image: self.arena.snapshot(),
        }
    }
    fn restore(&mut self, s: &Snapshot) -> Result<()> {
        if self.seed != s.seed || Rc::as_ptr(&self.arena) != s.owner.as_ptr() {
            return Err("incompatible checkpoint".into());
        }
        assert_eq!(unsafe { ffi::lua_gettop(self.l) }, 0);
        self.arena.restore(&s.image);
        Ok(())
    }
}
fn replay() -> Result<()> {
    let mut live = Game::start(19)?;
    let mut straight = Game::start(19)?;
    let initial = live.save();
    assert_eq!(live.call::<8>(c"observe", None)?, [4, 4, 0, 0, 1, 0, 1, 0]);
    let inputs = [2, -1, 3, 0, -2, 1, 1, -1];
    let trace = inputs
        .map(|i| straight.step(i))
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
    for (n, (input, want)) in inputs.into_iter().zip(&trace).enumerate() {
        assert_eq!(want[0], want[1]);
        assert_eq!(want[3], n as i32 + 1);
        assert_eq!((want[4], want[6], want[7]), (1, 1, want[0] + 48));
        assert_eq!(live.step(input)?, *want);
    }
    live.restore(&initial)?;
    assert_eq!(live.step(inputs[0])?, trace[0]);
    let first = live.save();
    for input in [11, -7, 5] {
        live.step(input)?;
    }
    let before = live.call::<8>(c"observe", None)?;
    for foreign in [straight.save(), Game::start(20)?.save()] {
        assert!(live.restore(&foreign).is_err());
        assert_eq!(live.call::<8>(c"observe", None)?, before);
    }
    live.restore(&initial)?;
    assert_ne!(
        live.step(inputs[1])?,
        trace[1],
        "stale boundary went unnoticed"
    );
    live.restore(&first)?;
    for (&input, want) in inputs[1..].iter().zip(&trace[1..]) {
        assert_eq!(live.step(input)?, *want);
    }
    for i in [3, 1, -1, 4] {
        assert_eq!(live.step(i)?, straight.step(i)?);
    }
    Ok(())
}
fn main() -> Result<()> {
    ax_bench::game::init_compiler();

    if std::env::args().nth(1).as_deref() == Some("bursts") {
        return bursts::run();
    }
    if std::env::args().nth(1).as_deref() == Some("correction") {
        return correction::demo();
    }
    if std::env::args().nth(1).as_deref() == Some("matrix") {
        return matrix::run();
    }
    replay()?;
    let mut game = Game::start(19)?;
    let mut captures = Vec::new();
    let mut restores = Vec::new();
    for _ in 0..101 {
        let t = Instant::now();
        let s = black_box(game.save());
        captures.push(t.elapsed().as_nanos());
        let t = Instant::now();
        game.restore(black_box(&s))?;
        restores.push(t.elapsed().as_nanos());
        black_box(&game);
    }
    captures.sort_unstable();
    restores.sort_unstable();
    println!(
        "bytes_per_image={CAPACITY} samples=101 capture_p50_ns={} capture_p95_ns={} restore_p50_ns={} restore_p95_ns={}",
        captures[50], captures[95], restores[50], restores[95]
    );
    Ok(())
}
#[test]
fn ax_compile_worker() {
    ax_bench::game::init_test_compiler(|_, _| {});
}
#[test]
fn confirmed_duel() -> Result<()> {
    ax_compile_worker();
    correction::demo()
}
#[test]
fn reuses_only_released_checkpoint_storage() -> Result<()> {
    let mut game = Game::start(19)?;
    let released = game.save();
    let released_ptr = released.image.as_ptr();
    let want = game.step(2)?;
    let retained = game.save();
    assert_ne!(retained.image.as_ptr(), released_ptr);
    drop(released);
    game.step(-1)?;
    let replacement = game.save();
    assert_eq!(replacement.image.as_ptr(), released_ptr);
    game.restore(&retained)?;
    assert_eq!(game.call::<8>(c"observe", None)?, want);
    Ok(())
}
#[test]
fn replay_across_gc() {
    replay().unwrap();
}
