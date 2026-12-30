pub(crate) mod scalar;

use mlua::{Error, Function, Lua, Result, StdLib, Table, VmState, chunk::ChunkMode, ffi};
use std::{
    cell::Cell,
    fmt,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Work,
    Memory,
    HostTimeout,
    Cancelled,
}

impl fmt::Display for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Work => "VM work budget exhausted",
            Self::Cancelled => "host operation cancelled",
            Self::Memory => "VM memory budget exhausted",
            Self::HostTimeout => "fatal host timeout (no game result)",
        })
    }
}
impl std::error::Error for Stop {}

// Development allowances shared by both embeddings, not AX machine limits.
pub(crate) const FIXTURE_WORK: u32 = 10_000;
pub(crate) const QUERY_BYTES: usize = 1 << 20;
pub(crate) const FIXTURE_WATCHDOG: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Meter {
    remaining: Cell<u32>,
    pub(crate) interrupt_cost: Cell<u32>,
    query_bytes: Cell<usize>,
    pub(crate) queries: crate::collision::game::Buffers,
    deadline: Cell<Option<Instant>>,
    stopped: Cell<Option<Stop>>,
    poll_countdown: Cell<u8>,
}

impl Meter {
    pub(crate) fn budget(work: u32) -> Self {
        Self {
            remaining: Cell::new(work),
            ..Self::default()
        }
    }

    pub(crate) fn begin(&self, work: u32, watchdog: Duration) -> Instant {
        let deadline = Instant::now() + watchdog;
        self.remaining.set(work);
        // A failed native call may have unwound through a pattern match.
        self.interrupt_cost.set(1);
        self.query_bytes.set(0);
        self.deadline.set(Some(deadline));
        self.poll_countdown.set(0);
        deadline
    }

    pub(crate) fn end(&self) {
        self.deadline.set(None);
    }

    // Native scans never overlap. The Game allocator owns result tables.
    pub(crate) fn reserve_query(&self, bytes: usize) -> std::result::Result<(), usize> {
        if bytes > QUERY_BYTES {
            return Err(bytes);
        }
        self.query_bytes.set(self.query_bytes.get().max(bytes));
        Ok(())
    }

    pub(crate) fn query_used(&self) -> usize {
        self.query_bytes.get()
    }

    pub(crate) fn interrupt(&self) -> std::result::Result<(), Stop> {
        if let Some(deadline) = self.deadline.get() {
            if Instant::now() >= deadline {
                return Err(self.record(Stop::HostTimeout));
            }
            self.charge(self.interrupt_cost.get())?;
        }
        Ok(())
    }

    // Sample time in Luau only. An explicit host interrupt (e.g. before
    // committing an edit) must check the deadline immediately.
    pub(crate) fn luau_interrupt(&self) -> std::result::Result<(), Stop> {
        if self.deadline.get().is_none() {
            return Ok(());
        }
        let countdown = self.poll_countdown.get();
        if countdown == 0 {
            self.interrupt()?;
            self.poll_countdown.set(63);
        } else {
            self.charge(self.interrupt_cost.get())?;
            self.poll_countdown.set(countdown - 1);
        }
        Ok(())
    }

    // Game consumes the stop at the protected boundary. A failed draw is
    // discarded; a failed update drops the instance. HostVm retains its latch.
    pub(crate) fn take_stop(&self) -> Option<Stop> {
        self.stopped.take()
    }

    fn record(&self, reason: Stop) -> Stop {
        self.stopped.set(Some(reason));
        reason
    }

    pub(crate) fn charge(&self, units: u32) -> std::result::Result<(), Stop> {
        let left = self
            .remaining
            .get()
            .checked_sub(units)
            .ok_or_else(|| self.record(Stop::Work))?;
        self.remaining.set(left);
        Ok(())
    }

    pub(crate) fn remaining(&self) -> u32 {
        self.remaining.get()
    }

    fn stop(&self, reason: Stop) -> Error {
        Error::external(self.record(reason))
    }
}

/// Charge host callbacks against the active protected dispatch, never a guest binding.
pub fn charge_native(lua: &Lua, units: u32) -> Result<()> {
    let meter = lua
        .app_data_ref::<Rc<Meter>>()
        .filter(|meter| meter.deadline.get().is_some())
        .ok_or_else(|| Error::runtime("native query outside host dispatch"))?;
    meter.charge(units).map_err(Error::external)
}

/// Chosen by the trusted launcher, never by guest source or its request.
#[derive(Clone, Copy)]
pub enum Profile {
    Game,
    Editor { allow_clock: bool },
    System,
}

/// Guest bindings, not the libraries opened for trusted host code. Document
/// automation is an Editor grant. System and clock-free Editor share the base.
#[derive(Clone, Copy)]
pub(crate) enum Bindings {
    Game,
    Base,
    Document,
}

impl Bindings {
    /// Push a fresh environment inside a protected call on a state with base open.
    /// No borrowed values or destructors cross an allocating Luau operation.
    pub(crate) unsafe fn push(self, l: *mut ffi::lua_State) {
        let extra = match self {
            Self::Game => Some(c"select"),
            Self::Base => None,
            Self::Document => Some(c"next"),
        };
        unsafe {
            ffi::lua_newtable(l);
            for name in [c"assert", c"error"].into_iter().chain(extra) {
                ffi::lua_rawgetfield(l, ffi::LUA_GLOBALSINDEX, name.as_ptr());
                if ffi::lua_iscfunction(l, -1) == 0 {
                    ffi::luaL_error(l, c"missing native binding".as_ptr());
                }
                ffi::lua_rawsetfield(l, -2, name.as_ptr());
            }
        }
    }

    pub(crate) fn environment(self, lua: &Lua) -> Result<Table> {
        // exec_raw protects allocation and roots the returned table in this VM.
        let env: Table = unsafe { lua.exec_raw((), |l| self.push(l))? };
        if matches!(self, Self::Document) {
            // Preserve the existing document surface (#334), not a qualification
            // decision. The primitive method route aliases this same table.
            const METHODS: &[&str] = &[
                "byte", "char", "find", "format", "gmatch", "gsub", "len", "lower", "match",
                "pack", "packsize", "rep", "reverse", "split", "sub", "unpack", "upper",
            ];
            lua.load_std_libs(StdLib::STRING)?;
            let upstream: Table = lua.globals().raw_get("string")?;
            let string = lua.create_table_with_capacity(0, METHODS.len())?;
            let mut count = 0;
            upstream.for_each::<String, Function>(|name, function| {
                if !METHODS.contains(&name.as_str()) || function.info().what != "C" {
                    return Err(Error::runtime("unreviewed document string method"));
                }
                count += 1;
                string.raw_set(name, function)
            })?;
            if count != METHODS.len() {
                return Err(Error::runtime("missing document string method"));
            }
            string.set_readonly(true);
            lua.type_metatable::<mlua::LuaString>()
                .ok_or_else(|| Error::runtime("missing document string metatable"))?
                .raw_set("__index", &string)?;
            env.raw_set("string", string)?;
        }
        Ok(env)
    }
}

pub struct HostVm {
    lua: Lua,
    clock: Option<Rc<Instant>>,
    meter: Rc<Meter>,
    work: u32,
    watchdog: Duration,
}

impl HostVm {
    /// Only bundled System code. The caller interprets requests after dispatch;
    /// neither the environment nor its modules receive native file handles.
    pub fn system(source: &str) -> Result<(Self, Function)> {
        let vm = Self::fixture(Profile::System, false)?;
        let handler = vm.run(|lua| {
            let env = Bindings::Base.environment(lua)?;
            env.set_readonly(true);
            lua.load(source)
                .set_mode(ChunkMode::Text)
                .set_environment(env)
                .eval()
        })?;
        Ok((vm, handler))
    }

    pub fn fixture(profile: Profile, request_clock: bool) -> Result<Self> {
        if request_clock && !matches!(profile, Profile::Editor { allow_clock: true }) {
            return Err(Error::runtime("editor clock not granted"));
        }
        // Experimental fixture settings, not AX machine limits.
        let mut vm = Self::new(2 << 20, FIXTURE_WORK, FIXTURE_WATCHDOG)?;
        vm.clock = request_clock.then(|| Rc::new(Instant::now()));
        Ok(vm)
    }

    pub(crate) fn new(bytes: usize, work: u32, watchdog: Duration) -> Result<Self> {
        Self::guarded(bytes, Rc::new(Meter::budget(work)), watchdog, None)
    }

    pub(crate) fn guarded(
        bytes: usize,
        meter: Rc<Meter>,
        watchdog: Duration,
        cancel: Option<Arc<AtomicBool>>,
    ) -> Result<Self> {
        let lua = Lua::new_with(StdLib::MATH, Default::default())?;
        if bytes < lua.used_memory() {
            return Err(Error::external(Stop::Memory));
        }
        lua.set_memory_limit(bytes)?;
        lua.gc_stop();
        let work = meter.remaining();
        lua.set_app_data(Rc::clone(&meter));
        let hook = Rc::clone(&meter);
        lua.set_interrupt(move |_| {
            if cancel
                .as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
            {
                return Err(hook.stop(Stop::Cancelled));
            }
            hook.luau_interrupt().map_err(Error::external)?;
            Ok(VmState::Continue)
        });
        Ok(Self {
            lua,
            clock: None,
            meter,
            work,
            watchdog,
        })
    }

    pub fn run<T>(&self, call: impl FnOnce(&Lua) -> Result<T>) -> Result<T> {
        if let Some(reason) = self.meter.stopped.get() {
            return Err(Error::external(reason));
        }
        if self.meter.deadline.get().is_some() {
            return Err(Error::runtime("nested host dispatch"));
        }
        let deadline = self.meter.begin(self.work, self.watchdog);
        let result = call(&self.lua);
        self.meter.end();
        // Collect at a fixed boundary, not on a machine-dependent pacing schedule.
        let result = result.and_then(|value| {
            self.lua.gc_collect()?;
            self.lua.gc_stop();
            Ok(value)
        });
        // Native work may finish without another interpreter interrupt.
        if Instant::now() >= deadline {
            return Err(self.meter.stop(Stop::HostTimeout));
        }
        if let Some(reason) = self.meter.stopped.get() {
            return Err(Error::external(reason));
        }
        match result {
            Err(err)
                if std::iter::successors(Some(&err), |e| e.parent())
                    .any(|e| matches!(e, Error::MemoryError(_))) =>
            {
                Err(self.meter.stop(Stop::Memory))
            }
            other => other,
        }
    }
}

/// Events supplied by the host, not a public cartridge API.
#[derive(Clone, Copy)]
pub enum Event {
    Press,
    Release,
    FocusLost,
    Redraw,
}

pub struct Editor {
    active: Option<(HostVm, Function)>,
    held: bool,
}

impl Editor {
    #[cfg(test)]
    pub(crate) fn active_handler(&self) -> &(HostVm, Function) {
        self.active.as_ref().unwrap()
    }

    pub fn start(source: &str, allow_clock: bool, request_clock: bool) -> Result<Self> {
        let vm = HostVm::fixture(Profile::Editor { allow_clock }, request_clock)?;
        let handler = vm.run(|lua| {
            let env = Bindings::Base.environment(lua)?;
            if let Some(clock) = &vm.clock {
                let clock = Rc::downgrade(clock);
                env.set(
                    "editor_clock",
                    lua.create_function(move |_, ()| {
                        clock
                            .upgrade()
                            .map(|start| start.elapsed().as_secs_f64())
                            .ok_or_else(|| Error::runtime("editor clock expired"))
                    })?,
                )?;
            }
            env.set_readonly(true);
            lua.load(source)
                .set_name("trusted-editor")
                .set_mode(ChunkMode::Text)
                .set_environment(env)
                .eval::<Function>()
        })?;
        Ok(Self {
            active: Some((vm, handler)),
            held: false,
        })
    }

    pub fn dispatch(&mut self, event: Event) -> Result<()> {
        let (vm, handler) = self
            .active
            .as_ref()
            .ok_or_else(|| Error::runtime("editor stopped"))?;
        let name = match event {
            Event::Press => {
                self.held = true;
                "press"
            }
            Event::Release => {
                self.held = false;
                "release"
            }
            Event::FocusLost => {
                self.held = false;
                "blur"
            }
            Event::Redraw => "redraw",
        };
        let result = vm.run(|_| handler.call::<()>((name, self.held)));
        if result.is_err() {
            self.cancel();
        }
        result
    }

    /// Called by the owner between synchronous events; no guest code runs during teardown.
    pub fn cancel(&mut self) {
        self.active = None;
        self.held = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_workspace_is_reusable_and_bounded() {
        let meter = Meter::default();
        meter.begin(1, FIXTURE_WATCHDOG);
        assert_eq!(meter.reserve_query(1 << 20), Ok(()));
        assert_eq!(meter.reserve_query(1 << 20), Ok(()));
        assert_eq!(meter.reserve_query((1 << 20) + 1), Err((1 << 20) + 1));
        assert_eq!(meter.reserve_query(256), Ok(()));
        assert_eq!(meter.query_used(), 1 << 20);
        meter.begin(1, FIXTURE_WATCHDOG);
        assert_eq!(meter.query_used(), 0);
    }

    #[test]
    fn document_rejects_non_native_method() -> Result<()> {
        let lua = Lua::new_with(StdLib::STRING, Default::default())?;
        lua.load("string.sub = function() return 'changed' end")
            .exec()?;
        assert!(
            matches!(Bindings::Document.environment(&lua), Err(e) if e.to_string().contains("unreviewed document string method"))
        );
        Ok(())
    }

    #[test]
    fn editor_grants_events_and_teardown() -> Result<()> {
        for profile in [
            Profile::Game,
            Profile::System,
            Profile::Editor { allow_clock: false },
        ] {
            assert!(
                matches!(HostVm::fixture(profile, true), Err(e) if e.to_string().contains("not granted"))
            );
        }
        for allowed in [false, true] {
            Editor::start(
                "assert(editor_clock == nil and io == nil and os == nil); return function() end",
                allowed,
                false,
            )?;
        }
        let mut app = Editor::start("return function() return editor_clock() end", true, true)?;
        let (vm, callback) = app.active.as_ref().unwrap();
        // Deliberately keep the old Lua closure callable after host cancellation.
        let _old_lua = vm.lua.clone();
        let stale = callback.clone();
        assert!(stale.call::<f64>(())? >= 0.0);
        assert!(
            vm.run(|_| vm.run(|_| Ok(())))
                .unwrap_err()
                .to_string()
                .contains("nested")
        );
        app.cancel();
        assert!(
            app.dispatch(Event::Redraw)
                .unwrap_err()
                .to_string()
                .contains("stopped")
        );
        let mut fresh = Editor::start(include_str!("../fixtures/editor-clock.luau"), true, true)?;
        assert!(
            stale
                .call::<f64>(())
                .unwrap_err()
                .to_string()
                .contains("expired")
        );
        for event in [Event::Press, Event::FocusLost, Event::Redraw] {
            fresh.dispatch(event)?;
        }
        // An unexpected fourth event makes the fixture assert. No more guest entries after failure.
        assert!(fresh.dispatch(Event::Redraw).is_err());
        assert!(
            fresh
                .dispatch(Event::Press)
                .unwrap_err()
                .to_string()
                .contains("stopped")
        );
        let mut busy = Editor::start("return function() while true do end end", false, false)?;
        assert_eq!(
            busy.dispatch(Event::Redraw).unwrap_err().downcast_ref(),
            Some(&Stop::Work)
        );
        assert!(
            busy.dispatch(Event::Redraw)
                .unwrap_err()
                .to_string()
                .contains("stopped")
        );
        Ok(())
    }

    #[test]
    fn editor_dispatch_boundaries() -> Result<()> {
        // One interrupt per numeric loop edge and one on return. Distinct
        // strings prevent interning from masking missed boundary collections.
        for (edges, doubles, stop) in [
            (9998, 18, None),
            (9999, 19, None),
            (10000, 19, Some(Stop::Work)),
            (9999, 20, Some(Stop::Memory)),
            (9999, 19, None),
        ] {
            let source = format!(
                "local n=0; return function() n+=1; local x=n..'';
                 for i=1,{doubles} do x=x..x end; for i=1,{} do end end",
                edges - doubles
            );
            let mut app = Editor::start(&source, true, true)?;
            let clock = Rc::downgrade(app.active_handler().0.clock.as_ref().unwrap());
            if let Some(reason) = stop {
                let err = app.dispatch(Event::Press).unwrap_err();
                assert_eq!(err.downcast_ref(), Some(&reason), "{err}");
                assert!(!app.held && clock.upgrade().is_none());
                assert!(
                    app.dispatch(Event::Redraw)
                        .unwrap_err()
                        .to_string()
                        .contains("stopped")
                );
            } else {
                for _ in 0..6 {
                    app.dispatch(Event::Press)?;
                    let vm = &app.active_handler().0;
                    assert_eq!(vm.meter.remaining.get(), FIXTURE_WORK - edges - 1);
                    assert!(!vm.lua.gc_is_running());
                    assert!(vm.lua.used_memory() < 1 << 19);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn work_allowance_resets_only_at_host_entry() -> Result<()> {
        let vm = HostVm::new(2 << 20, 100, Duration::from_secs(5))?;
        let f = vm.lua.load("for i = 1, 60 do end").into_function()?;
        for _ in 0..3 {
            vm.run(|_| f.call::<()>(()))?;
        }
        let error = vm
            .run(|_| {
                f.call::<()>(())?;
                f.call::<()>(())
            })
            .unwrap_err();
        assert_eq!(error.downcast_ref(), Some(&Stop::Work));
        assert_eq!(
            vm.run(|_| Ok(())).unwrap_err().downcast_ref(),
            Some(&Stop::Work)
        );
        Ok(())
    }

    #[test]
    fn luau_polls_are_sampled_but_native_checks_stay_immediate() {
        let inactive = Meter::budget(0);
        assert_eq!(inactive.luau_interrupt(), Ok(()));
        assert_eq!(inactive.interrupt(), Ok(()));

        let meter = Meter::default();
        meter.begin(2, FIXTURE_WATCHDOG);
        assert_eq!(meter.luau_interrupt(), Ok(()));
        meter.deadline.set(Some(Instant::now()));
        assert_eq!(meter.interrupt(), Err(Stop::HostTimeout));
        assert_eq!(meter.take_stop(), Some(Stop::HostTimeout));

        meter.begin(1, Duration::ZERO);
        assert_eq!(meter.luau_interrupt(), Err(Stop::HostTimeout));
        assert_eq!(meter.take_stop(), Some(Stop::HostTimeout));

        meter.begin(64, FIXTURE_WATCHDOG);
        assert_eq!(meter.luau_interrupt(), Ok(()));
        meter.deadline.set(Some(Instant::now()));
        for _ in 0..63 {
            assert_eq!(meter.luau_interrupt(), Ok(()));
        }
        assert_eq!(meter.remaining(), 0);
        assert_eq!(meter.luau_interrupt(), Err(Stop::HostTimeout));
        assert_eq!(meter.take_stop(), Some(Stop::HostTimeout));

        meter.begin(1, FIXTURE_WATCHDOG);
        assert_eq!(meter.luau_interrupt(), Ok(()));
        assert_eq!(meter.luau_interrupt(), Err(Stop::Work));
        assert_eq!(meter.take_stop(), Some(Stop::Work));
    }

    #[test]
    fn editor_live_heap_exact_fit() -> Result<()> {
        // Host-only allocations, not a new guest binding. Keep the handler
        // rooted and measure the pinned allocator's large-buffer overhead.
        let app = Editor::start("return function() end", false, false)?;
        let vm = &app.active_handler().0;
        let overhead = vm.run(|lua| {
            let _probe = lua.create_buffer_with_capacity(64 << 10)?;
            Ok(lua.used_memory() - (64 << 10))
        })?;
        let cap = 2 << 20;
        for total in [cap - 1, cap, cap + 1] {
            let result = vm.run(|lua| {
                let _buffer = lua.create_buffer_with_capacity(total - overhead)?;
                Ok(lua.used_memory())
            });
            if total > cap {
                assert_eq!(result.unwrap_err().downcast_ref(), Some(&Stop::Memory));
            } else {
                assert_eq!(result?, total);
            }
        }
        Ok(())
    }

    #[test]
    fn aggregate_heap_boundary() -> Result<()> {
        let pair = |vm: &HostVm| -> Result<usize> {
            let _first = vm.lua.create_buffer_with_capacity(64 << 10)?;
            let _second = vm.lua.create_buffer_with_capacity(64 << 10)?;
            Ok(vm.lua.used_memory())
        };
        let peak = pair(&HostVm::fixture(Profile::Game, false)?)?;
        for bytes in [peak, peak - 1, peak - 1, peak] {
            let vm = HostVm::new(bytes, 100, Duration::from_secs(5))?;
            let result = vm.run(|_| pair(&vm));
            if bytes == peak {
                assert_eq!(result?, peak);
            } else {
                let error = result.unwrap_err();
                assert_eq!(error.downcast_ref(), Some(&Stop::Memory), "{error}");
                assert_eq!(
                    vm.run(|_| Ok(())).unwrap_err().downcast_ref(),
                    Some(&Stop::Memory)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn stop_latency() -> Result<()> {
        for native in [false, true] {
            let mut worst = Duration::ZERO;
            for _ in 0..16 {
                let vm = HostVm::new(2 << 20, u32::MAX, Duration::from_millis(2))?;
                // Test-only bounded host call: no interpreter interrupt during the call.
                let f = if native {
                    vm.lua.create_function(|_, ()| {
                        std::thread::sleep(Duration::from_millis(8));
                        Ok(())
                    })?
                } else {
                    vm.lua.load("for i = 1, 100000000 do end").into_function()?
                };
                let mut cutoff = None;
                let error = vm
                    .run(|_| {
                        cutoff = vm.meter.deadline.get();
                        f.call::<()>(())
                    })
                    .unwrap_err();
                worst = worst.max(cutoff.unwrap().elapsed());
                assert_eq!(error.downcast_ref(), Some(&Stop::HostTimeout));
                assert_eq!(
                    vm.run(|_| Ok(())).unwrap_err().downcast_ref(),
                    Some(&Stop::HostTimeout)
                );
            }
            eprintln!("watchdog deadline to host return: native={native}, n=16, max={worst:?}");
        }
        Ok(())
    }
}
