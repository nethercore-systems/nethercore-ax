//! Host-owned local files. Only a bundled System handler can return a request.
use super::{Budgets, CartridgeSlot, Delivery, Game, input, launch, rows};
use ax_bench::{
    cartridge::{Rom, budget::Reservation},
    game::Context,
    host::HostVm,
};
use ax_graphics::canvas::Quad;
use mlua::{Function, Table, Value};
use std::{
    ffi::OsString,
    fs::{self, File},
    path::{Path, PathBuf},
};

type Result<T, E = &'static str> = std::result::Result<T, E>;

#[derive(Debug)]
pub struct SystemFailure;

#[cfg(all(test, windows))]
mod tests;
const SOURCE: &str = concat!(
    "local widgets = (function()\n",
    include_str!("../../examples/menu/widgets.luau"),
    "\nend)()\n",
    include_str!("launcher.luau")
);

pub fn route(args: &[OsString]) -> Option<Option<PathBuf>> {
    match args {
        [] => Some(None),
        [arg] if !arg.as_encoded_bytes().starts_with(b"-") && extension(arg.as_ref(), "axrom") => {
            Some(Some(arg.into()))
        }
        _ => None,
    }
}
fn extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
}
fn file(path: &Path, ext: &str) -> Result<File> {
    let error = "Choose a regular local file.";
    if !extension(path, ext) {
        return Err(error);
    }
    let path = std::path::absolute(path).map_err(|_| error)?;
    #[cfg(windows)]
    {
        use std::{
            os::windows::fs::MetadataExt,
            path::{Component, Prefix},
        };
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
        };
        let mut parts = path.components();
        let Some(Component::Prefix(prefix)) = parts.next() else {
            return Err(error);
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            return Err(error);
        };
        let root = [u16::from(letter), 58, 92, 0];
        // SAFETY: NUL-terminated drive root. No mapped shares or unknown drives.
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6)
            || parts.any(|part| part.as_os_str().as_encoded_bytes().contains(&b':'))
        {
            return Err(error);
        }
        let parents: Vec<_> = path.ancestors().skip(1).collect();
        for parent in parents.into_iter().rev() {
            if fs::symlink_metadata(parent)
                .map_err(|_| error)?
                .file_attributes()
                & FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                return Err(error);
            }
        }
    }
    if !fs::symlink_metadata(&path).is_ok_and(|m| launch::regular(&m)) {
        return Err(error);
    }
    File::open(path).map_err(|_| "Cannot read the file. Check access and try again.")
}

fn label(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .chars()
        .take(49)
        .collect()
}

pub struct Launcher<'a> {
    handler: Function,
    vm: HostVm,
    slot: CartridgeSlot<'a, Rom<'a>>,
    recent: Vec<PathBuf>,
    selected: Option<PathBuf>,
    setup: Option<(Context, String)>,
    pub message: &'static str,
}
impl<'a> Launcher<'a> {
    pub fn new(budgets: &'a Budgets) -> Result<Self> {
        let (vm, handler) = HostVm::system(SOURCE).map_err(|_| "system")?;
        Ok(Self {
            handler,
            vm,
            slot: CartridgeSlot::new(budgets),
            recent: vec![],
            selected: None,
            setup: None,
            message: "",
        })
    }
    pub fn back(&mut self, message: &'static str) {
        self.slot.unload();
        self.selected = None;
        self.setup = None;
        self.message = message;
    }
    pub fn select(&mut self, path: PathBuf) -> Result<()> {
        self.back("");

        self.slot
            .read_rom(file(&path, "axrom")?, None)
            .map_err(|e| {
                if e.is_host_error() {
                    "Cannot load cartridge. Check file access and memory."
                } else {
                    "Invalid or unsupported ROM. Choose another cartridge."
                }
            })?;
        let rom = self.slot.installed().unwrap();

        super::check_compiler_input(rom.source())
            .map_err(|_| "Game source exceeds the compiler limit.")?;
        self.selected = Some(path);
        Ok(())
    }
    fn session(&mut self, path: &Path) -> Result<()> {
        let error = "Invalid session. Choose a matching session file.";
        let bytes = super::files::bounded(file(path, "json")?, "session", input::JSON_LIMIT)
            .map_err(|_| error)?;
        let (ctx, _) = input::session_bytes(&bytes).map_err(|_| error)?;
        if ctx.teams.len() != 2 {
            return Err("Choose a session for two local players.");
        }
        let name = format!("{}  Seed {}", ctx.mode, ctx.seed);
        self.setup = Some((ctx, name));
        self.message = "";
        Ok(())
    }
    fn dispatch(
        &self,
        event: &str,
        [x, y]: [f64; 2],
    ) -> Result<(Value, Option<Table>), SystemFailure> {
        self.vm
            .run(|_| {
                self.handler.call((
                    event,
                    x,
                    y,
                    self.recent.iter().map(|p| label(p)).collect::<Vec<_>>(),
                    self.selected.as_deref().map(label),
                    self.setup.as_ref().map(|s| s.1.as_str()),
                    self.message,
                    cfg!(windows),
                ))
            })
            .map_err(|_| SystemFailure)
    }
    pub fn paint(&self, budgets: &'a Budgets) -> Result<(Vec<Quad>, Reservation<'a>)> {
        let (_, rows) = self.dispatch("paint", [-1.; 2]).map_err(|_| "system")?;
        self.vm
            .run(|_| rows::paint(rows.unwrap(), budgets))
            .map_err(|_| "frame_memory")
    }
    pub fn event(
        &mut self,
        event: &str,
        point: [f64; 2],
        pick: impl FnOnce(bool) -> Result<Option<PathBuf>>,
    ) -> Result<bool, SystemFailure> {
        let (request, _) = self.dispatch(event, point)?;
        let selection = match request {
            Value::Nil => return Ok(false),
            Value::Integer(i) => {
                let index = (i as usize).checked_sub(1).ok_or(SystemFailure)?;
                let path = self.recent.get(index).ok_or(SystemFailure)?.clone();
                self.select(path).inspect_err(|_| {
                    self.recent.remove(index);
                })
            }
            Value::String(s) => match s.as_bytes().as_ref() {
                b"open" => pick(false).and_then(|path| path.map_or(Ok(()), |p| self.select(p))),
                b"session" => pick(true).map(|path| {
                    if let Some(path) = path
                        && let Err(message) = self.session(&path)
                    {
                        self.setup = None;
                        self.message = message;
                    }
                }),
                b"back" => {
                    self.back("");
                    Ok(())
                }
                b"play" if self.selected.is_some() && self.setup.is_some() => return Ok(true),
                _ => return Err(SystemFailure),
            },
            _ => return Err(SystemFailure),
        };
        if let Err(message) = selection {
            self.back(message);
        } else {
            self.dispatch("reset", [-1.; 2])?;
        }
        Ok(false)
    }
    // Only the admitted ROM and explicit setup survive a host reset. The
    // previous game's window, seats and history have dropped before start.
    pub fn play(
        &mut self,
        mut run: impl FnMut(&Self, Game, super::ActionSchema) -> Result<bool>,
    ) -> Result<()> {
        loop {
            let (game, schema) = self.start()?;
            if !run(self, game, schema)? {
                return Ok(());
            }
        }
    }
    fn start(&mut self) -> Result<(Game, super::ActionSchema)> {
        let (context, _) = self.setup.as_ref().ok_or("Choose a session file.")?;
        let rom = self.slot.installed().ok_or("Choose a cartridge.")?;
        let schema = rom
            .actions()
            .map_err(|_| "Cannot load controls.")?
            .ok_or("Missing control layout.")?;
        if !matches!(
            schema.declarations(),
            [(_, ax_bench::input::ActionKind::Button)]
        ) {
            return Err("Local play requires one button per player.");
        }
        let game = Game::from_rom(rom, context, Delivery::Live).map_err(|e| match e {
            ax_bench::game::Fault::Invalid(_) => "Check the session, mode and cartridge source.",
            _ => "Game failed to start. Check cartridge and session.",
        })?;
        let path = self.selected.as_ref().unwrap();
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.clone());
        self.recent.truncate(6);
        Ok((game, schema))
    }
    #[cfg(windows)]
    pub fn rom(&self) -> &ax_bench::cartridge::Rom<'_> {
        self.slot.installed().unwrap()
    }
}
