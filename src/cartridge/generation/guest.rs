//! Isolated, synchronous invocation. Only immutable output bytes outlive the VM.
use super::{
    Definition, Failure, Layer, Load, Param, Pool, Problem, Source, Stop,
    cache::{Lookup, Plan},
    units,
};
use crate::{
    game::{DIAGNOSTIC_CHARS, Fault, Game, compile_generator},
    host::{Bindings, HostVm},
};
use mlua::{
    Buffer, Error, Function, IntoLuaMulti, Lua, StdLib, Table, Value, chunk::ChunkMode, ffi,
};
use std::{cell::Cell, io::Read, rc::Rc};

// Keep guest errors in Luau until we have bounded the diagnostic. A normal
// Function::call would copy the full message and traceback to the host.
fn protected(lua: &Lua, entry: Function, args: impl IntoLuaMulti) -> mlua::Result<Value> {
    let mut status = ffi::LUA_OK;
    // SAFETY: exec_raw puts entry below its arguments. lua_pcall replaces
    // them with exactly one result or error and catches Luau exceptions.
    let value = unsafe {
        lua.exec_raw((entry, args), |l| {
            status = ffi::lua_pcall(l, ffi::lua_gettop(l) - 1, 1, 0);
        })?
    };
    match (status, value) {
        (ffi::LUA_OK, value) => Ok(value),
        (ffi::LUA_ERRMEM, _) => Err(Error::external(Stop::Memory)),
        (_, Value::Error(error)) => Err(*error),
        (_, Value::String(message)) => {
            let bytes = message.as_bytes();
            let prefix = &bytes[..bytes.len().min(4 * DIAGNOSTIC_CHARS)];
            Err(Error::RuntimeError(
                String::from_utf8_lossy(prefix).into_owned(),
            ))
        }
        _ => Err(Error::runtime("texture raised a non-string error")),
    }
}

impl Load<'_> {
    pub(super) fn invoke<'s, S: Into<Source<'s>> + Copy>(
        &mut self,
        recipe: Definition<'_, S>,
        layer_bytes: usize,
        images: &mut Vec<Layer>,
        cache: Option<&mut Plan<'_>>,
    ) -> Result<(), Failure> {
        let source = recipe.source.into();
        self.charge("compiler", 1 + units(source.len()))?;
        let owned;
        let mut scratch;
        let (wrapper, code) = match source {
            Source::Compiled { wrapper, guest, .. } => (wrapper, guest),
            Source::Text(text) => {
                // Includes the parent pipe buffer and the decoded guest.
                scratch =
                    self.reserve("compiler", Pool::Temporary, 2 * Game::COMPILER_REPLY + 1)?;
                self.compiler_peak = self.compiler_peak.max(
                    self.pools
                        .usage(Pool::Temporary)
                        .live
                        .saturating_add(Game::COMPILER_BYTES),
                );
                let compiled = compile_generator(text, &self.cancel);
                self.check()?;
                owned = compiled.map_err(|e| {
                    self.failure(
                        "compiler",
                        match e {
                            Fault::Invalid(message) => Problem::Script(message),
                            _ => Problem::Compiler,
                        },
                    )
                })?;
                scratch.shrink_to(owned.0.capacity() + owned.1.capacity());
                (owned.0.as_slice(), owned.1.as_slice())
            }
        };
        self.charge("bytecode", units(wrapper.len() + code.len()))?;
        self.charge("setup", 1 + recipe.params.len() + recipe.layers.len())?;

        let _heap = self.reserve("VM", Pool::Temporary, self.limits.heap)?;
        // Startup, planning, bytecode and setup apply even to a hit. Only
        // substitute the exact debit from this point through final copy-out.
        let pending =
            match cache.map(|c| c.lookup(self, recipe.size, recipe.layers, layer_bytes, images)) {
                Some(Lookup::Hit(work)) => {
                    self.charge("generation", work as usize)?;
                    return Ok(());
                }
                Some(Lookup::Miss(save)) => Some((save, self.work())),
                _ => None,
            };
        // Keep a host root for the frozen layer map through final collection.
        // No guest allocation can reuse a resident buffer's payload allowance.
        let mut roots = None;
        let vm = HostVm::guarded(
            self.limits.heap,
            self.meter.clone(),
            self.limits.watchdog,
            Some(self.cancel.clone()),
        )
        .map_err(|_| self.failure("VM", Problem::Host(Stop::Memory)))?;
        let native = Rc::new(Native::default());
        let stage = Cell::new("setup");
        let result = vm.run(|lua| {
            let driver = lua
                .load(wrapper)
                .set_name("texture call")
                .set_mode(ChunkMode::Binary)
                .into_function()?;
            let (env, call) = environment(lua, &native, driver)?;
            let launch_heap = self.launch_base.map(|_| self.limits.heap);
            let job = arguments(lua, recipe, layer_bytes, &native, launch_heap)?;
            let layers = roots.insert(job.raw_get::<Table>("layers")?);
            stage.set("module");
            let module = lua
                .load(code)
                .set_name("texture")
                .set_mode(ChunkMode::Binary)
                .set_environment(env)
                .into_function()?;
            let Value::Function(run) = protected(lua, module, ())? else {
                return Err(Error::runtime("texture module must return a function"));
            };
            stage.set("generate");
            protected(lua, call, (run, job))?;
            let n = layer_bytes;
            for &slot in recipe.layers {
                stage.set(slot.name());
                let buf: Buffer = layers.raw_get(slot.name())?;
                if buf.len() != n {
                    return Err(Error::runtime("invalid layer size"));
                }
                native.charge(lua, "copy out", n)?;
                let mut bytes = Vec::new();
                bytes
                    .try_reserve_exact(n)
                    .map_err(|_| Error::external(Stop::Memory))?;
                bytes.resize(n, 0);
                buf.cursor()
                    .read_exact(&mut bytes)
                    .map_err(Error::external)?;
                images.push(Layer {
                    slot,
                    size: recipe.size,
                    bytes,
                });
            }
            Ok(())
        });
        self.check()?;
        if result.is_ok()
            && let Some((save, before)) = pending
        {
            *save = self.work() - before;
        }
        result.map_err(|e| match e.downcast_ref::<Stop>().copied() {
            Some(Stop::Work) => {
                let (name, request) = native.failed.get().unwrap_or((stage.get(), 1));
                self.limit(
                    name,
                    "work",
                    self.work() as usize,
                    request,
                    self.limits.work as usize,
                )
            }
            Some(Stop::Memory) => match native.allocation.get() {
                Some((name, used, bytes)) if bytes > self.limits.heap.saturating_sub(used) => {
                    self.limit(name, "VM heap", used, bytes, self.limits.heap)
                }
                _ => self.failure(stage.get(), Problem::Host(Stop::Memory)),
            },
            Some(stop) => self.failure(stage.get(), Problem::Host(stop)),
            None => {
                let message = match e {
                    Error::RuntimeError(s) => s,
                    other => other.to_string(),
                };
                // Bound native tracebacks and authored text by the same character count.
                let end = message
                    .char_indices()
                    .nth(DIAGNOSTIC_CHARS)
                    .map_or(message.len(), |(i, _)| i);
                self.failure(stage.get(), Problem::Script(message[..end].to_owned()))
            }
        })
    }
}

#[derive(Default)]
struct Native {
    failed: Cell<Option<(&'static str, usize)>>,
    allocation: Cell<Option<(&'static str, usize, usize)>>,
    resident: Cell<usize>,
}

impl Native {
    // The existing allocator enforces the heap, including VM overhead. Add
    // diagnostics only when the contents alone already explain a refusal.
    fn allocate(
        &self,
        lua: &Lua,
        name: &'static str,
        bytes: usize,
        create: impl FnOnce() -> mlua::Result<Buffer>,
    ) -> mlua::Result<Buffer> {
        self.charge(lua, name, bytes)?;
        let used = lua.used_memory().saturating_sub(self.resident.get());
        create().inspect_err(|_| self.allocation.set(Some((name, used, bytes))))
    }

    fn charge(&self, lua: &Lua, name: &'static str, bytes: usize) -> mlua::Result<()> {
        let n = units(bytes);
        crate::host::charge_native(lua, n as u32).inspect_err(|_| self.failed.set(Some((name, n))))
    }
}

fn arguments<S>(
    lua: &Lua,
    r: Definition<'_, S>,
    bytes: usize,
    native: &Native,
    launch_heap: Option<usize>,
) -> mlua::Result<Table> {
    let [width, height] = r.size;
    let job = lua.create_table_from([("width", width), ("height", height)])?;
    // Parameter equality and the effective inputs must agree, even for -0.
    let canonical = |x: f64| if x == 0.0 { 0.0 } else { x };
    let fields = lua.create_table_with_capacity(0, r.params.len())?;
    for &(name, value) in r.params {
        match value {
            Param::Flag(b) => fields.raw_set(name, b)?,
            Param::Number(n) => fields.raw_set(name, canonical(n))?,
            Param::Vector(xs) => {
                let vector = lua.create_sequence_from(xs.iter().copied().map(canonical))?;
                vector.set_readonly(true);
                fields.raw_set(name, vector)?;
            }
        }
    }
    fields.set_readonly(true);
    job.raw_set("params", fields)?;
    job.raw_set("seed", r.seed)?;
    let layers = lua.create_table_with_capacity(0, r.layers.len())?;
    for &slot in r.layers {
        let output = if let Some(heap) = launch_heap {
            // Only the pre-reserved pixels are outside the normal heap. Grow
            // the bound immediately before each allocation, before guest code.
            native.charge(lua, "zero layer", bytes)?;
            let resident = native.resident.get() + bytes;
            lua.set_memory_limit(heap + resident)?;
            let buffer = lua.create_buffer_with_capacity(bytes)?;
            native.resident.set(resident);
            buffer
        } else {
            native.allocate(lua, "zero layer", bytes, || {
                lua.create_buffer_with_capacity(bytes)
            })?
        };
        layers.raw_set(slot.name(), output)?;
    }
    layers.set_readonly(true);
    job.raw_set("layers", layers)?;
    job.set_readonly(true);
    Ok(job)
}

fn size(value: Value) -> mlua::Result<usize> {
    let n = match value {
        Value::Integer(n) => n as f64,
        Value::Number(n) => n,
        _ => -1.0,
    };
    if !(0.0..=f64::from(i32::MAX)).contains(&n) || n.fract() != 0.0 {
        return Err(Error::runtime("expected a nonnegative buffer index"));
    }
    Ok(n as usize)
}

fn length(buf: &Buffer, start: usize, count: Option<Value>) -> mlua::Result<usize> {
    let remaining = buf
        .len()
        .checked_sub(start)
        .ok_or_else(|| Error::runtime("buffer offset"))?;
    let n = count.map_or(Ok(remaining), size)?;
    if n > remaining {
        return Err(Error::runtime("buffer length"));
    }
    Ok(n)
}

pub(crate) fn texture_environment(lua: &Lua) -> mlua::Result<Table> {
    let driver = lua.load(super::DRIVER).into_function()?;
    Ok(environment(lua, &Rc::default(), driver)?.0)
}

fn environment(
    lua: &Lua,
    native: &Rc<Native>,
    driver: Function,
) -> mlua::Result<(Table, Function)> {
    lua.load_std_libs(StdLib::BUFFER)?;
    let env = Bindings::Game.environment(lua)?;
    env.raw_set("type", lua.globals().raw_get::<Function>("type")?)?;
    let math: Table = lua.globals().raw_get("math")?;
    let selected = lua.create_table()?;
    for name in ["floor", "isfinite", "lerp", "sqrt"] {
        selected.raw_set(name, math.raw_get::<Function>(name)?)?;
    }
    selected.raw_set("pow", crate::host::scalar::power(lua)?)?;
    selected.set_readonly(true);
    env.raw_set("math", selected)?;
    let upstream: Table = lua.globals().raw_get("buffer")?;
    let buffer = lua.create_table()?;
    let (call, byte, word, fill): (Function, Function, Function, Function) =
        driver.call(&upstream)?;
    buffer.raw_set("writeu8", byte)?;
    buffer.raw_set("writeu32", word)?;
    // Size-dependent upstream calls are precharged, including omitted counts.
    let create: Function = upstream.raw_get("create")?;
    let w = native.clone();
    buffer.raw_set(
        "create",
        lua.create_function(move |lua, n: Value| {
            let bytes = size(n)?;
            w.allocate(lua, "buffer.create", bytes, || create.call::<Buffer>(bytes))
        })?,
    )?;
    let w = native.clone();
    buffer.raw_set(
        "fill",
        lua.create_function(
            move |lua, (buf, offset, byte, count): (Buffer, Value, Value, Option<Value>)| {
                let start = size(offset)?;
                let n = length(&buf, start, count)?;
                w.charge(lua, "buffer.fill", n)?;
                fill.call::<()>((buf, start, byte, n))
            },
        )?,
    )?;
    let copy: Function = upstream.raw_get("copy")?;
    let w = native.clone();
    buffer.raw_set(
        "copy",
        lua.create_function(
            move |lua,
                  (dst, to, src, from, count): (
                Buffer,
                Value,
                Buffer,
                Option<Value>,
                Option<Value>,
            )| {
                let to = size(to)?;
                let from = from.map_or(Ok(0), size)?;
                let n = length(&src, from, count)?;
                if to > dst.len() || n > dst.len() - to {
                    return Err(Error::runtime("buffer destination"));
                }
                w.charge(lua, "buffer.copy", n)?;
                copy.call::<()>((dst, to, src, from, n))
            },
        )?,
    )?;
    buffer.set_readonly(true);
    env.raw_set("buffer", buffer)?;
    env.set_readonly(true);
    Ok((env, call))
}
