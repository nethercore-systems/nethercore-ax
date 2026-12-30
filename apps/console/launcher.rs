//! Host-owned local files. Only a bundled System handler can return a request.
use super::{Budgets, Delivery, Game, input, launch, rows};
use ax_core::{
    cartridge::{Rom, budget::Reservation},
    game::{Context, Diagnostics},
    host::HostVm,
    peer::Selection,
};
use ax_graphics::canvas::{Canvas, Quad, Scale};
use mlua::{Function, Table, Value};
use std::{
    ffi::OsString,
    fs::{self, File},
    path::{Path, PathBuf},
};

type Result<T, E = &'static str> = std::result::Result<T, E>;

#[derive(Debug)]
pub struct SystemFailure;

/// Keep a game fault intact until the launcher has both the diagnostic
/// and the cartridge identity. Setup prompts need only one line.
#[derive(Debug)]
pub(super) enum PlayError {
    Setup(&'static str),
    Stopped(super::Failure),
}

impl From<&'static str> for PlayError {
    fn from(message: &'static str) -> Self {
        Self::Setup(message)
    }
}

impl From<super::Failure> for PlayError {
    fn from(failure: super::Failure) -> Self {
        Self::Stopped(failure)
    }
}

#[cfg(windows)]
mod controls;
#[cfg(windows)]
pub(crate) use controls::playing::Playing;
#[cfg(windows)]
mod library;
#[cfg(windows)]
pub(crate) mod progress;
#[cfg(windows)]
mod room;
mod settings;
use settings::Preset;
#[cfg(all(test, windows))]
mod tests;
const SOURCE: &str = concat!(
    "local widgets = (function()\n",
    include_str!("../shared/widgets.luau"),
    "\nend)()\n",
    "local settings = (function()\n",
    include_str!("launcher/settings.luau"),
    "\nend)()\n",
    "local players = (function()\n",
    include_str!("launcher/players.luau"),
    "\nend)()\n",
    "local progress = (function()\n",
    include_str!("launcher/progress.luau"),
    "\nend)()\n",
    "local controls = (function()\n",
    include_str!("launcher/controls.luau"),
    "\nend)()\n",
    "local playing = (function()\n",
    include_str!("launcher/playing.luau"),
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
fn local_path(path: &Path) -> Result<PathBuf, Problem> {
    let error = Problem::Unreadable("Choose a regular local file.");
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
                .map_err(Problem::access)?
                .file_attributes()
                & FILE_ATTRIBUTE_REPARSE_POINT
                != 0
            {
                return Err(error);
            }
        }
    }
    Ok(path)
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Problem {
    Missing,
    Unreadable(&'static str),
    Unsupported,
    Invalid,
    #[cfg(windows)]
    Changed,
    #[cfg(windows)]
    Checking,
}

impl Problem {
    fn cartridge(error: ax_core::cartridge::RomError) -> Self {
        if error.is_host_error() {
            Self::Unreadable("Check file access or free memory and retry.")
        } else {
            Self::Invalid
        }
    }

    fn access(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::Missing,
            _ => Self::Unreadable("Cannot read the file. Check access and try again."),
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Missing => "File missing. Open another copy.",
            Self::Unreadable(reason) => reason,
            Self::Unsupported => "Missing control layout.",
            Self::Invalid => "Invalid or unsupported ROM. Choose another cartridge.",
            #[cfg(windows)]
            Self::Changed => "Saved copy changed.",
            #[cfg(windows)]
            Self::Checking => "Checking game...",
        }
    }
}

fn regular_file(path: &Path, ext: &str) -> Result<File, Problem> {
    let path = local_path(path)?;
    if !extension(&path, ext)
        || !launch::regular(&fs::symlink_metadata(&path).map_err(Problem::access)?)
    {
        return Err(Problem::Unreadable("Choose a regular local file."));
    }
    File::open(path).map_err(Problem::access)
}

fn file(path: &Path, ext: &str) -> Result<File> {
    regular_file(path, ext).map_err(Problem::message)
}

fn label(path: &Path, title: Option<&str>) -> String {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    title.unwrap_or(&file).chars().take(49).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Cartridge,
    Session,
    Recording,
}

// Never retain a decoded game or a set of match rules in the library.
#[derive(Clone)]
struct Cartridge {
    path: PathBuf,
    label: String,
    digest: [u8; 32],
    problem: Option<Problem>,
    #[cfg(windows)]
    downloaded: bool,
}

impl Cartridge {
    fn library_label(&self, games: &[Self], managing: bool, preview: bool) -> String {
        let label = self.label.trim();
        let label = if preview {
            format!("Preview - {label:.36}")
        } else {
            label.to_owned()
        };
        if managing
            || games.iter().any(|other| {
                other.digest != self.digest && other.label.trim().eq_ignore_ascii_case(&label)
            })
        {
            let build = super::files::hex(&self.digest[..6]);
            if managing {
                format!("{label:.24}   {build}")
            } else {
                format!("{label:.28}   Build {build}")
            }
        } else {
            label
        }
    }
}

pub struct Launcher<'a> {
    handler: Function,
    vm: std::rc::Rc<HostVm>,
    inspection: Option<Selection<'a>>,
    recent: Vec<Cartridge>,
    managing: bool,
    #[cfg(windows)]
    checks: Option<library::Checks>,
    #[cfg(windows)]
    library_wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    #[cfg(windows)]
    first_hidden: Option<usize>,
    #[cfg(windows)]
    library: Option<library::Library>,
    #[cfg(windows)]
    texture_profile: Option<PathBuf>,
    #[cfg(windows)]
    pub(crate) progress: Option<progress::Progress>,
    #[cfg(windows)]
    bindings: controls::Bindings,
    #[cfg(windows)]
    pub(crate) video: crate::video::Menu,
    #[cfg(windows)]
    library_warning: Option<&'static str>,
    first: usize,
    viewport: [u32; 2],
    selected: Option<Cartridge>,
    preview: Option<Cartridge>,
    digest: [u8; 32],
    setup: Option<(Context, Table)>,
    preset: Option<Preset>,
    pub message: &'static str,
    // Console 0 hosts. Other IDs identify the window the host invited.
    pub(super) owner: u8,
    pub waiting: bool,
    #[cfg(windows)]
    pub close: bool,
    owners: Vec<u8>,
    local_limit: usize,
    // This Console's device preference, filtered to seats it actually owns at play.
    pub(super) controls: [u8; ax_core::input::MAX_SLOTS],
    recording: Option<PathBuf>,
    late: Option<u16>,
    pub(super) report: Vec<String>,
    diagnostics: Diagnostics,
    #[cfg(windows)]
    invitation: super::direct::Invitation,
    #[cfg(windows)]
    lobby: room::Lobby,
    budgets: &'a Budgets,
    #[cfg(windows)]
    pending: Option<Pending<'a>>,
    #[cfg(windows)]
    pub connection: Option<super::direct::Wire>,
}

#[cfg(windows)]
struct Pending<'a> {
    round: super::direct::Round<'a>,
    progress: Option<progress::Progress>,
    profile: crate::local::Profile,
    _charge: Option<Reservation<'a>>,
}

impl<'a> Launcher<'a> {
    pub fn new(budgets: &'a Budgets) -> Result<Self> {
        let (vm, handler) = HostVm::system(SOURCE).map_err(|_| "system")?;
        #[cfg(windows)]
        let (owner, invitation) = super::direct::Invitation::guest().unwrap_or_default();
        Ok(Self {
            handler,
            vm: std::rc::Rc::new(vm),
            inspection: None,
            recent: vec![],
            managing: false,
            #[cfg(windows)]
            checks: None,
            #[cfg(windows)]
            library_wake: std::sync::Arc::new(|| {}),
            #[cfg(windows)]
            first_hidden: None,
            #[cfg(windows)]
            library: None,
            #[cfg(windows)]
            texture_profile: None,
            #[cfg(windows)]
            progress: None,
            #[cfg(windows)]
            bindings: Default::default(),
            #[cfg(windows)]
            video: Default::default(),
            #[cfg(windows)]
            library_warning: None,
            first: 0,
            viewport: [480, 270],
            selected: None,
            preview: None,
            digest: [0; 32],
            setup: None,
            preset: None,
            message: "",
            #[cfg(windows)]
            owner,
            #[cfg(not(windows))]
            owner: 0,
            waiting: false,
            #[cfg(windows)]
            close: false,
            owners: vec![],
            local_limit: 0,
            controls: std::array::from_fn(|i| (i + 1) as u8),
            recording: None,
            late: None,
            report: vec![],
            diagnostics: Diagnostics::player(),
            #[cfg(windows)]
            invitation,
            #[cfg(windows)]
            lobby: Default::default(),
            budgets,
            #[cfg(windows)]
            pending: None,
            #[cfg(windows)]
            connection: None,
        })
    }
    pub fn back(&mut self, message: &'static str) {
        self.inspection = None;
        self.selected = None;
        self.managing = false;
        self.first = 0;
        self.digest = [0; 32];
        #[cfg(windows)]
        {
            self.bindings = Default::default();
        }
        self.setup = None;
        self.preset = None;
        self.message = message;
        self.report.clear();
        self.owners.clear();
        self.local_limit = 0;
        self.recording = None;
        self.late = None;
    }
    pub fn select(&mut self, path: PathBuf) -> Result<()> {
        self.back("");
        let path = std::path::absolute(&path).map_err(|_| "Cannot open this file.")?;
        let loaded = self.load(&path);
        let remembered = self.recent.iter().find(|item| item.path == path);
        #[cfg(windows)]
        if let Some(item) = remembered
            && item.downloaded
            && loaded.as_ref().ok() != Some(&item.digest)
        {
            self.inspection = None;
            self.library_warning = Some("Open a good copy to repair it, or rejoin.");
            return Err(loaded.err().unwrap_or(Problem::Changed.message()));
        }
        self.digest = loaded?;
        let label = label(
            &path,
            self.rom().and_then(Rom::title).or_else(|| {
                remembered
                    .filter(|p| p.digest == self.digest)
                    .map(|p| p.label.as_str())
            }),
        );
        self.selected = Some(Cartridge {
            #[cfg(windows)]
            downloaded: remembered.is_some_and(|item| item.downloaded),
            path,
            label,
            digest: self.digest,
            problem: None,
        });
        #[cfg(windows)]
        if let Some((digest, index, context)) = &self.invitation.preset
            && digest == &self.digest
        {
            return self.choose(Some(*index), context.seed);
        }
        let mut seed = [0; 2];
        getrandom::getrandom(&mut seed).map_err(|_| "Cannot start a new game.")?;
        self.choose(None, u16::from_le_bytes(seed))
    }
    // Workshop owns the staged copy until Console exits. Remember any other
    // game the player opens, even one with the same name or digest.
    pub(super) fn select_startup(&mut self, path: PathBuf, standalone: bool) -> Result<()> {
        self.select(path)?;
        if !standalone {
            self.preview = self.selected.clone();
        }
        Ok(())
    }
    fn is_preview(&self, game: &Cartridge) -> bool {
        self.preview.as_ref().is_some_and(|p| p.path == game.path)
    }
    fn rom(&self) -> Option<&Rom<'a>> {
        self.inspection.as_ref().map(Selection::rom)
    }

    fn load(&mut self, path: &Path) -> Result<[u8; 32]> {
        let result = regular_file(path, "axrom").and_then(|file| {
            #[cfg(windows)]
            let selected = if let Some(base) = self.texture_profile.as_deref() {
                Selection::inspect_local(self.budgets, file, &|| library::textures(base))
            } else {
                Selection::inspect(self.budgets, file)
            };
            #[cfg(not(windows))]
            let selected = Selection::inspect(self.budgets, file);
            let selected = selected.map_err(Problem::cartridge)?;
            if !selected.rom().has_actions() {
                return Err(Problem::Unsupported);
            }
            let digest = selected.digest();
            self.inspection = Some(selected);
            Ok(digest)
        });
        #[cfg(windows)]
        if let Some(item) = self.recent.iter_mut().find(|c| c.path == path) {
            // Hide a superseded export immediately. Only playing the new
            // build replaces the saved entry, never a declined offer.
            item.problem = item.check(result);
        }
        result.map_err(Problem::message)
    }

    fn listing(&self) -> impl Iterator<Item = (usize, &Cartridge)> + Clone {
        self.recent.iter().enumerate().filter(|(_, c)| {
            #[cfg(windows)]
            if c.problem == Some(Problem::Checking) {
                return true;
            }
            self.managing || c.problem.is_none()
        })
    }

    fn row_index(&self, row: usize) -> Result<usize, SystemFailure> {
        self.listing()
            .nth(row.checked_sub(1).ok_or(SystemFailure)?)
            .map(|(i, _)| i)
            .ok_or(SystemFailure)
    }

    fn session(&mut self, path: &Path) -> Result<()> {
        let error = "Invalid session. Choose a matching session file.";
        let bytes = super::files::bounded(file(path, "json")?, "session", input::JSON_LIMIT)
            .map_err(|_| error)?;
        let ctx = input::session_bytes(&bytes).map_err(|_| error)?;
        let schema = self.schema()?;
        self.configure(schema, ctx, None)
    }
    fn configure(
        &mut self,
        schema: super::ActionSchema,
        ctx: Context,
        preset: Option<Preset>,
    ) -> Result<()> {
        let rom = self.rom().unwrap();
        let local_limit = match &preset {
            Some(p) => p.local_limit,
            None => {
                rom.check_session(&ctx)
                    .map_err(|_| "Invalid session. Check the mode, player count and teams.")?;
                rom.local_player_limit(&ctx.mode, &schema)
                    .map_err(|_| "Cannot read game modes.")?
            }
        };
        let ctx = rom.resolve_params(&ctx).into_owned();
        let slots = ctx.teams.len();
        let fits = |owners: &[u8]| super::direct::valid_owners(owners, slots, local_limit);
        #[cfg(windows)]
        let incompatible = self.owner != 0
            && self.invitation.roster.len() == slots
            && !fits(&self.invitation.roster);
        let setup = self
            .vm
            .run(|lua| {
                let info = lua.create_table()?;
                info.set("game", settings::view(lua, &ctx)?)?;
                info.set("custom", preset.is_none())?;
                info.set("localLimit", local_limit)?;
                if let Some(p) = &preset {
                    p.show(&info)?;
                }
                #[cfg(windows)]
                {
                    info.set("inviteSlots", self.invitation.roster.len())?;
                    info.set("inviteOverLimit", incompatible)?;
                }
                Ok(info)
            })
            .map_err(|_| "Cannot show session controls.")?;
        // On returning to a compatible mode, restore the host's groups
        // even when the temporary layout would also fit.
        if slots != self.slots()
            || (slots > 1 && !fits(&self.owners))
            || (self.owner != 0 && self.local_limit != local_limit)
        {
            let consoles = slots.div_ceil(local_limit.min(input::GAMEPADS)).max(2);
            self.owners = (0..slots).map(|i| (i * consoles / slots) as u8).collect();
            #[cfg(windows)]
            {
                // Either end can retry an existing desktop invitation after a mismatch.
                let roster = if self.invitation.roster.is_empty() {
                    self.lobby.active_seats()
                } else {
                    &self.invitation.roster
                };
                if fits(roster) {
                    self.owners.copy_from_slice(roster);
                }
            }
            self.recording = None;
        }
        #[cfg(windows)]
        if self.setup.is_none() {
            if self.owner == 0
                && let Some(progress) = &mut self.progress
            {
                progress.select(&self.digest);
            }
            self.bindings.profile = self.load_profile(&self.digest, &schema);
        }
        self.local_limit = local_limit;
        self.setup = Some((ctx, setup));
        self.preset = preset;
        self.message = "";
        Ok(())
    }
    pub fn slots(&self) -> usize {
        self.setup.as_ref().map_or(0, |(ctx, _)| ctx.teams.len())
    }
    fn choose_multiplayer(&mut self) -> Result<()> {
        let preset = self.preset.as_ref().ok_or("Choose a multiplayer game.")?;
        let previous = preset.index;
        let next = preset
            .multiplayer()
            .ok_or("Solo only. Open a multiplayer game.")?;
        self.choose(Some(next), self.setup.as_ref().unwrap().0.seed)?;
        // Browsing host options must not change the local game.
        self.preset.as_mut().unwrap().return_to = Some(previous);
        Ok(())
    }
    /// Keep the compact layout readable. Spend extra height on rows before
    /// magnifying the whole interface. Paint and hit testing share this fit.
    pub fn reflow(&mut self, [w, h]: [u32; 2], dpi: f64) -> Canvas {
        let scale = (2. * dpi)
            .round()
            .max(1.)
            .min(f64::from(w.max(1)) / 480.)
            .min(f64::from(h.max(1)) / 270.);
        let prior = self.visible();
        self.viewport = [
            ((f64::from(w) / scale) as u32).clamp(480, 720),
            ((f64::from(h) / scale) as u32).clamp(270, 540),
        ];
        if prior != self.visible() && self.first > 0 && self.listing().count() <= self.visible() {
            self.first = 0;
        }
        Canvas::scaled([0, 0, w.max(1), h.max(1)], Some(self.viewport), Scale::Fit)
    }

    fn visible(&self) -> usize {
        6 + (self.viewport[1] as usize - 270) / 22
    }

    fn dispatch(
        &self,
        event: &str,
        [x, y]: [f64; 2],
    ) -> Result<(Value, Option<Table>), SystemFailure> {
        self.vm
            .run(|lua| {
                #[cfg(windows)]
                let lobby = self.lobby.view(lua, self)?;
                #[cfg(not(windows))]
                let lobby = lua.create_table()?;
                lobby.set("controls", self.controls.as_slice())?;
                lobby.set("width", self.viewport[0])?;
                lobby.set("height", self.viewport[1])?;
                lobby.set("visible", self.visible())?;
                lobby.set("first", self.first)?;
                lobby.set("total", self.listing().count())?;
                let page = self.listing().map(|(_, c)| c).skip(self.first).take(
                    if self.selected.is_none() {
                        self.visible()
                    } else {
                        0
                    },
                );
                #[cfg(windows)]
                {
                    lobby.set("firstHidden", self.first_hidden)?;
                    self.bindings.view(lua, &lobby, self.rom().map(|r| &**r))?;
                    self.video.view(&lobby)?;
                    if self.owner == 0
                        && self.preset.is_some()
                        && let Some(progress) = &self.progress
                    {
                        progress.view(&lobby)?;
                    }
                    lobby.set("save", self.library.is_some())?;
                    lobby.set("roomProgress", self.progress.is_some())?;
                    lobby.set("libraryWarning", self.library_warning)?;
                    lobby.set("managing", self.managing)?;
                    lobby.set("checking", self.checks.is_some())?;
                    lobby.set(
                        "cleaning",
                        self.checks.as_ref().is_some_and(|job| job.cleaning),
                    )?;
                    if self.managing && self.library.is_some() && self.checks.is_none() {
                        lobby.set("stale", self.stale_shortcuts().count())?;
                    }
                    let failures = self.recent.iter().filter_map(Cartridge::failure);
                    lobby.set("unavailable", failures.count())?;
                    let problems = page.clone().map(|c| c.failure().unwrap_or_default());
                    lobby.set("problems", problems.collect::<Vec<_>>())?;
                    lobby.set(
                        "owned",
                        page.clone().map(|c| c.downloaded).collect::<Vec<_>>(),
                    )?;
                }
                self.handler.call((
                    event,
                    x,
                    y,
                    page.map(|p| p.library_label(&self.recent, self.managing, self.is_preview(p)))
                        .collect::<Vec<_>>(),
                    self.selected.as_ref().map(|p| p.label.as_str()),
                    self.setup.as_ref().map(|s| &s.1),
                    self.slots(),
                    self.message,
                    cfg!(windows),
                    self.owner,
                    self.waiting,
                    self.owners.clone(),
                    self.recording.as_deref().map(|p| label(p, None)),
                    self.late,
                    self.report.clone(),
                    lobby,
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
        pick: impl FnOnce(Choice) -> Result<Option<PathBuf>>,
    ) -> Result<bool, SystemFailure> {
        #[cfg(windows)]
        if self.owner != 0 && !self.waiting && !super::direct::Invitation::connected() {
            self.cancel("Host disconnected. Start a new session.");
            self.dispatch("reset", [-1.; 2])?;
            return Ok(false);
        }
        self.action(event, point, pick)
    }
    fn action(
        &mut self,
        event: &str,
        point: [f64; 2],
        pick: impl FnOnce(Choice) -> Result<Option<PathBuf>>,
    ) -> Result<bool, SystemFailure> {
        let (request, _) = self.dispatch(event, point)?;
        #[cfg(windows)]
        let management_page = self.managing.then_some(self.first);
        #[cfg(windows)]
        if !request.is_nil() {
            self.library_warning = None;
        }
        let selection = match request {
            Value::Nil => return Ok(false),
            Value::Table(request)
                if self.selected.is_none()
                    && request.contains_key("scroll").map_err(|_| SystemFailure)? =>
            {
                let first: usize = request.get("scroll").map_err(|_| SystemFailure)?;
                self.first = first.min(self.listing().count().saturating_sub(1));
                return Ok(false);
            }
            #[cfg(windows)]
            Value::Table(request)
                if self.owner == 0
                    && self.preset.is_some()
                    && request
                        .contains_key("progress")
                        .map_err(|_| SystemFailure)? =>
            {
                let slots = self.slots();
                let progress = self.progress.as_mut().ok_or(SystemFailure)?;
                self.message = progress
                    .request(&request, slots, &self.recent)
                    .unwrap_or_else(|reason| reason);
                return Ok(false);
            }
            #[cfg(windows)]
            Value::Table(request)
                if request.contains_key("player").map_err(|_| SystemFailure)? =>
            {
                let index: usize = request.get("player").map_err(|_| SystemFailure)?;
                let name: String = request.get("name").map_err(|_| SystemFailure)?;
                self.message = self
                    .lobby
                    .set_name(index.checked_sub(1).ok_or(SystemFailure)?, &name)
                    .err()
                    .unwrap_or("");
                return Ok(false);
            }
            #[cfg(windows)]
            Value::Table(request)
                if self.managing
                    && self.selected.is_none()
                    && request.contains_key("remove").map_err(|_| SystemFailure)? =>
            {
                let row: usize = request.get("remove").map_err(|_| SystemFailure)?;
                let index = self.row_index(row)?;
                self.message = self.remove_game(index).err().unwrap_or("");
                return Ok(false);
            }
            #[cfg(windows)]
            Value::Table(request)
                if request.contains_key("display").map_err(|_| SystemFailure)? =>
            {
                let index = request.get("display").map_err(|_| SystemFailure)?;
                let next = self.video.change(index).ok_or(SystemFailure)?;
                self.message = if self
                    .library
                    .as_ref()
                    .is_some_and(|lib| lib.save_display(&next).is_ok())
                {
                    "Graphics saved."
                } else {
                    "Only for this launch. Cannot save settings."
                };
                self.video.settings = next;
                return Ok(false);
            }
            #[cfg(windows)]
            Value::Table(request)
                if request.contains_key("binding").map_err(|_| SystemFailure)? =>
            {
                self.message = self.bindings_request(&request).err().unwrap_or("");
                return Ok(false);
            }
            Value::Table(request)
                if request
                    .contains_key("controls")
                    .map_err(|_| SystemFailure)? =>
            {
                let [a, b] = request
                    .get::<[usize; 2]>("controls")
                    .map_err(|_| SystemFailure)?;
                if a >= self.controls.len() || b >= self.controls.len() {
                    return Err(SystemFailure);
                }
                self.controls.swap(a, b);
                return Ok(false);
            }
            Value::Table(request) if request.contains_key("edit").map_err(|_| SystemFailure)? => {
                self.message = self.edit(&request).err().unwrap_or("");
                return Ok(false);
            }
            Value::Integer(i) if self.selected.is_some() && i >= 0 => {
                let seed = self.setup.as_ref().ok_or(SystemFailure)?.0.seed;
                self.message = self.choose(Some(i as usize), seed).err().unwrap_or("");
                return Ok(false);
            }
            Value::Table(seats) if self.slots() > 2 => {
                let owners = self
                    .vm
                    .run(|_| seats.sequence_values().collect::<mlua::Result<Vec<u8>>>())
                    .map_err(|_| SystemFailure)?;
                if !super::direct::valid_owners(&owners, self.slots(), self.local_limit)
                    || (self.owner != 0 && owners.iter().max() != self.owners.iter().max())
                {
                    return Err(SystemFailure);
                }
                if self.owners != owners {
                    self.owners = owners;
                    self.recording = None;
                    self.message = "";
                }
                return Ok(false);
            }
            Value::Integer(i) if self.selected.is_none() => {
                let index = self.row_index(i as usize)?;
                let path = self.recent.get(index).ok_or(SystemFailure)?.path.clone();
                self.select(path).inspect_err(|_| {
                    #[cfg(windows)]
                    if self.library.is_none() {
                        self.recent.remove(index);
                    }
                    #[cfg(not(windows))]
                    self.recent.remove(index);
                })
            }
            Value::String(s) => match s.as_bytes().as_ref() {
                #[cfg(windows)]
                b"clean_shortcuts"
                    if self.managing && self.selected.is_none() && self.checks.is_none() =>
                {
                    self.message = "";
                    self.clean_shortcuts();
                    return Ok(false);
                }
                #[cfg(windows)]
                b"copy_report" if !self.report.is_empty() => {
                    self.message =
                        if clipboard_win::set_clipboard_string(&self.report.join("\r\n")).is_ok() {
                            "Details copied"
                        } else {
                            "Clipboard busy. Retry."
                        };
                    return Ok(false);
                }
                #[cfg(windows)]
                b"manage" if self.selected.is_none() => {
                    self.managing = !self.managing;
                    let problem = self.listing().position(|(_, c)| c.failure().is_some());
                    if let Some(row) = problem {
                        self.first = row / self.visible() * self.visible();
                    } else if !self.managing {
                        self.first = 0;
                    }
                    self.message = "";
                    return Ok(false);
                }
                #[cfg(windows)]
                kind @ (b"paste_name" | b"paste_seed" | b"paste_value") => {
                    self.paste_setting(kind, &room::clipboard().unwrap_or_default())?;
                    return Ok(false);
                }
                b"open" => pick(Choice::Cartridge).and_then(|path| {
                    if let Some(path) = path {
                        self.select(path)?;
                        #[cfg(windows)]
                        if self.lobby.choosing_offer() && self.slots() == 1 {
                            self.choose_multiplayer()?;
                        }
                    }
                    Ok(())
                }),
                b"session" if self.selected.is_some() => {
                    match pick(Choice::Session) {
                        Ok(Some(path)) => {
                            if let Err(e) = self.session(&path) {
                                self.message = e;
                                return Ok(false);
                            }
                        }
                        Err(e) => {
                            self.message = e;
                            return Ok(false);
                        }
                        Ok(None) => return Ok(false),
                    }
                    Ok(())
                }
                action @ (b"mode" | b"multiplayer") if self.setup.is_some() => {
                    let result = if action == b"multiplayer" {
                        self.choose_multiplayer()
                    } else {
                        self.choose(None, self.setup.as_ref().unwrap().0.seed)
                    };
                    if let Err(e) = result {
                        self.message = e;
                        self.dispatch("reset", [-1.; 2])?;
                    }
                    return Ok(false);
                }
                #[cfg(windows)]
                command if self.owner == 0 && command.starts_with(b"lan_") => {
                    if let Err(message) = self.lobby(&command[4..]) {
                        self.message = message;
                    }
                    Ok(())
                }
                #[cfg(windows)]
                b"host" | b"join"
                    if !self.waiting
                        && self.slots() >= 2
                        && self.selected.is_some()
                        && (s.as_bytes().as_ref() == b"join") == (self.owner != 0) =>
                {
                    if let Err(message) = self.prepare() {
                        self.message = message;
                        return Ok(false);
                    }
                    self.message = "";
                    self.waiting = true;
                    Ok(())
                }
                #[cfg(windows)]
                b"close" if self.waiting && self.owner != 0 => {
                    self.stop_waiting("");
                    Ok(())
                }
                #[cfg(windows)]
                b"cancel" if self.waiting && self.owner == 0 => {
                    self.cancel("");
                    Ok(())
                }
                b"seat" if self.owner == 0 && self.slots() == 2 => {
                    self.owners.swap(0, 1);
                    self.recording = None;
                    return Ok(false);
                }
                b"input" => {
                    self.message = "";
                    if self.recording.take().is_none() {
                        match pick(Choice::Recording) {
                            Ok(path) => self.recording = path,
                            Err(e) => self.message = e,
                        }
                    }
                    return Ok(false);
                }
                b"erase" => {
                    self.message = "";
                    self.late = self.late.filter(|n| *n >= 10).map(|n| n / 10);
                    return Ok(false);
                }
                [digit @ b'0'..=b'9'] => {
                    let value = u32::from(self.late.unwrap_or(0)) * 10 + u32::from(*digit - b'0');
                    let limit = if self.recording.is_some() {
                        super::SCRIPT_TICKS
                    } else {
                        super::LIVE_TICKS
                    };
                    if value < u32::from(limit - 1) {
                        self.late = Some(value as u16);
                        self.message = ""
                    } else {
                        self.message = "Delay tick exceeds the session limit."
                    }
                    return Ok(false);
                }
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
            #[cfg(windows)]
            if let Some(first) = management_page {
                self.managing = true;
                self.first = first;
                self.clamp_page();
            }
        }
        self.dispatch("reset", [-1.; 2])?;
        Ok(false)
    }
    #[cfg(windows)]
    fn stop_waiting(&mut self, message: &'static str) {
        // The waiting child has published a port on process-owned stdout.
        // Only leaving this launcher closes both pipes, including a racing
        // ticket. Never close borrowed stdio or stop a child from the host.
        self.close = self.owner != 0;
        self.cancel(message);
    }
    #[cfg(windows)]
    fn cancel(&mut self, message: &'static str) {
        self.waiting = false;
        self.invitation = Default::default();
        if self.owner != 0 {
            // A recording belongs to the guest's seats, even if the host
            // happens to have the same number of players.
            self.recording = None;
            self.owner = 0;
        }
        self.connection = None;
        self.pending = None;
        self.message = message;
    }

    #[cfg(windows)]
    pub fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.lobby.redraw)
    }

    #[cfg(windows)]
    pub fn poll(&mut self) -> bool {
        if !self.waiting {
            return false;
        }
        if let Some(ready) = self.poll_lobby() {
            return ready;
        }
        let preset = self
            .preset
            .as_ref()
            .map(|p| (self.digest, p.index, &self.setup.as_ref().unwrap().0));
        match self.invitation.poll(&self.owners, self.owner, preset) {
            Ok(Some(wire)) => {
                self.waiting = false;
                self.connection = Some(wire);
                true
            }
            Ok(None) => false,
            Err(_) => {
                self.stop_waiting("Connection lost. Host a new session.");
                false
            }
        }
    }

    #[cfg(windows)]
    // Host/Join is the file snapshot boundary. Keep the same charged
    // installation and decoded rows through agreement, never reopen on Ready.
    fn prepare(&mut self) -> Result<()> {
        let budgets = self.budgets;
        if self.owner != 0
            && !self.invitation.roster.is_empty()
            && self.invitation.roster.len() != self.slots()
        {
            return Err("Choose a session with the same player count as Host.");
        }
        if self.owner != 0
            && !self.invitation.roster.is_empty()
            && !super::direct::valid_owners(&self.invitation.roster, self.slots(), self.local_limit)
        {
            return Err("Too many players on one Console for this mode. Ask Host to regroup.");
        }
        let seats = (self.slots() > 2).then_some((self.owners.as_slice(), self.owner));
        let width = seats.map_or(1, |(ids, owner)| {
            ids.iter().filter(|&&id| id == owner).count()
        });
        let (recording, charge) = if let Some(path) = &self.recording {
            let (schema, bytes, hold) = read_recording(path, budgets, width)?;
            let decoded = bytes.len() / super::Sample::BYTE_LEN * size_of::<super::Sample>();
            let rows = budgets
                .reserve(super::Pool::Temporary, decoded)
                .map_err(|_| "Not enough memory for the recording.")?;
            (Some((schema, bytes, hold)), Some(rows))
        } else {
            (None, None)
        };
        let rom = file(&self.selected.as_ref().unwrap().path, "axrom")?;
        let context = &self.setup.as_ref().unwrap().0;
        let installation = match self.inspection.take() {
            Some(selected) => super::direct::reuse(selected, rom, context),
            None => super::direct::load(budgets, rom, context),
        }
        .map_err(|e| peer_message(&e))?;
        let round = super::direct::prepare(
            installation,
            recording
                .as_ref()
                .map(|(s, b, _)| (s.as_slice(), b.as_slice())),
            self.late,
            self.digest,
            seats,
        )
        .map_err(|e| peer_message(&e))?;
        self.pending = Some(
            self.stage_round(round, charge)
                .map_err(|e| peer_message(&e))?,
        );
        Ok(())
    }

    #[cfg(windows)]
    pub fn peer(
        &mut self,
        events: &mut winit::event_loop::EventLoop<()>,
        wire: super::direct::Wire,
    ) {
        let Pending {
            round,
            progress,
            profile,
            _charge,
        } = self.pending.take().unwrap();
        let mut retry = false;
        let private = wire.transport().is_some();
        let peer = wire.local.peer;
        let controls = crate::local::Controls {
            order: &self.controls,
            profile,
        };
        let digest = *round.digest();
        self.diagnostics = Diagnostics::player();
        let player = self.peer_player(controls, &round, progress.as_ref());
        let (confirmed, result) = super::direct::window(
            events,
            self.budgets,
            wire,
            round,
            player,
            self.diagnostics.clone(),
        );
        let (message, lines) = match result {
            Ok(lines) => ("", lines),
            Err(e) => {
                retry =
                    !private && matches!(e.reason, "incompatible_setup" | "incompatible_context");
                match peer_recovery(&e, private, peer, confirmed) {
                    Some(message) => (message, Vec::new()),
                    None => ("", stop_report(&e, &digest, &self.diagnostics)),
                }
            }
        };
        self.played(confirmed.is_some(), progress);
        self.back(message);
        if !retry {
            self.cancel(message);
        }
        self.report = lines;
    }

    // Only the selected identity and session survive a host reset. Read
    // fresh media after the old window, seats and history have dropped.
    pub fn play(
        &mut self,
        mut run: impl FnMut(&mut Self, Game, super::ActionSchema, &mut bool) -> Result<bool, PlayError>,
    ) -> Result<(), PlayError> {
        #[cfg(windows)]
        let mut save_warning = None;
        loop {
            let mut presented = false;
            let result = self
                .start()
                .and_then(|(game, schema)| run(self, game, schema, &mut presented));
            // Count a displayed game even when a later frame failed or F5
            // requested a fresh installation. Never write during the draw.
            if presented {
                self.remember_selection(None);
            }
            #[cfg(windows)]
            if self.preset.is_some()
                && let Some(progress) = &mut self.progress
            {
                // Reopening on F5 must not hide a failed flush from the last window.
                save_warning = progress.finish().or(save_warning);
                self.library_warning = save_warning.or(self.library_warning);
            }
            if !result? {
                return Ok(());
            }
            // F5 starts a fresh installation. Pick up edits made during play.
            #[cfg(windows)]
            {
                let schema = self.schema()?;
                self.bindings.profile = self.load_profile(&self.digest, &schema);
            }
        }
    }

    pub(super) fn finish_play(&mut self, result: Result<(), PlayError>) {
        match result {
            Ok(()) => self.back(""),
            Err(PlayError::Setup(message)) => self.back(message),
            Err(PlayError::Stopped(e)) => {
                let report = stop_report(&e, &self.digest, &self.diagnostics);
                self.back("");
                self.report = report;
            }
        }
    }

    fn schema(&mut self) -> Result<super::ActionSchema> {
        // A local upload or a peer attempt consumes the inspection slot.
        // Reopen only at setup and require the exact selection.
        if self.inspection.is_none() {
            let path = self
                .selected
                .as_ref()
                .ok_or("Choose a cartridge.")?
                .path
                .clone();
            if self.load(&path)? != self.digest {
                self.inspection = None;
                return Err("Cartridge changed. Open it again.");
            }
        }
        self.rom()
            .ok_or("Choose a cartridge.")?
            .actions()
            .map_err(|_| "Cannot load controls.")?
            .ok_or(Problem::Unsupported.message())
    }
    fn start(&mut self) -> Result<(Game, super::ActionSchema), PlayError> {
        if self.slots() > self.local_limit {
            return Err("Too many players here. Choose fewer players or Play with friends.".into());
        }
        let schema = self.schema()?;
        #[cfg(windows)]
        if self.slots() > input::GAMEPADS {
            crate::local::Layout::for_play(&schema, self.slots(), &self.bindings.profile)
                .map_err(|e| play_message(&e))?;
        }
        let (context, _) = self.setup.as_ref().ok_or("Choose a cartridge.")?;
        let rom = self.inspection.as_ref().ok_or("Choose a cartridge.")?.rom();
        self.diagnostics = Diagnostics::player();
        let launch = || {
            Game::from_rom_with_diagnostics(
                rom,
                context,
                Delivery::Live,
                Some(self.diagnostics.clone()),
            )
        };
        #[cfg(windows)]
        let game = if self.owner == 0
            && self.preset.is_some()
            && let Some(progress) = &mut self.progress
        {
            let values = progress.launch(context.teams.len());
            let starts = ax_core::save_slot::starting_values(&values);
            Game::from_rom_with_saves(
                rom,
                context,
                Delivery::Live,
                &starts,
                Some(self.diagnostics.clone()),
            )
        } else {
            launch()
        };
        #[cfg(not(windows))]
        let game = launch();
        let game = game.map_err(super::Failure::from)?;
        Ok((game, schema))
    }
    fn remember_selection(&mut self, _offered: Option<&[u8]>) {
        if let Some(selected) = self.selected.clone() {
            #[cfg(windows)]
            let selected = if _offered.is_none() && !selected.matches_file() {
                // The path may have been re-exported while this game ran.
                // Never retire an older shortcut for an unplayed replacement.
                self.library_warning = Some("File changed or unavailable. Game not added.");
                return;
            } else if let Some(lib) = &self.library {
                let Ok(saved) = lib.saved_copy(&selected, _offered, &self.recent) else {
                    self.library_warning =
                        Some("Cannot repair saved copy. Check access and retry.");
                    return;
                };
                // A preview can repair an existing download. Otherwise
                // replay the checked stage in this window only, even if a
                // stale shortcut with the same digest is still being checked.
                if saved.is_none() && self.is_preview(&selected) {
                    self.remember(selected);
                    return;
                }
                let item = saved.as_ref().unwrap_or(&selected);
                self.library_warning = lib
                    .remember(item, &selected.path, &self.recent, self.preview.as_ref())
                    .err();
                if saved.is_some() {
                    self.recent.retain(|p| p.path != selected.path);
                }
                saved.unwrap_or(selected)
            } else {
                selected
            };
            self.remember(selected);
        }
    }
    fn remember(&mut self, game: Cartridge) {
        self.recent
            .retain(|p| p.path != game.path && p.digest != game.digest);
        self.recent.insert(0, game);
        self.first = 0;
    }
    #[cfg(windows)]
    pub fn media(
        &mut self,
    ) -> (
        ax_core::cartridge::SoundBank<'a>,
        ax_core::cartridge::Artwork,
    ) {
        self.inspection.take().unwrap().into_media()
    }
}

pub(crate) fn identity(digest: Option<&[u8; 32]>) -> String {
    let console = launch::current_hash()
        .map(|v| super::files::hex(&v[..6]))
        .unwrap_or_else(|_| "unknown".into());
    let Some(digest) = digest else {
        return format!("AX Console {console}");
    };
    format!(
        "AX Console {console}   ROM {}",
        super::files::hex(&digest[..6])
    )
}

// Setup and connection errors keep their room-specific recovery actions.
// Failures while preparing or running the game use the local play report.
#[cfg(windows)]
fn peer_recovery(
    e: &super::Failure,
    private: bool,
    peer: u8,
    confirmed: Option<super::Frame>,
) -> Option<&'static str> {
    if e.status == "invalid_input" {
        return Some(peer_message(e));
    }
    let message = playtest_disconnect(peer, confirmed, e.reason)?;
    Some(if private { message } else { peer_message(e) })
}

// The same rows go to the clipboard. Only the local player capture supplies
// detail. Failure.detail can contain OS messages or connection information.
fn stop_report(e: &super::Failure, digest: &[u8; 32], capture: &Diagnostics) -> Vec<String> {
    let phase = match e.failed_tick {
        Some(tick) if tick >= 0 && e.phase == "admission" => format!("play   tick {tick}"),
        Some(tick) if tick >= 0 => format!("{}   tick {tick}", e.phase),
        _ if e.phase == "draw" => "draw   initial frame".into(),
        _ => e.phase.into(),
    };
    let mut rows = vec![
        "Game stopped".into(),
        play_message(e).into(),
        format!("Stage    {phase}"),
        format!("Reason   {}", e.reason),
    ];
    if let Some((line, detail)) = e.game_diagnostic(capture) {
        if let Some(line) = line {
            rows.push(format!("Linked Game line {line}"));
        }
        // At 480 x 270 ten rows fit above Back and Copy details.
        let mut rest = detail.as_str();
        while rest.len() > 56 && rows.len() < 7 {
            let prefix = &rest[..rest.floor_char_boundary(56)];
            let end = prefix.rfind(' ').unwrap_or(prefix.len());
            rows.push(prefix[..end].to_owned());
            rest = rest[end..].trim_start();
        }
        if rest.len() > 56 {
            rows.push(format!("{}...", &rest[..rest.floor_char_boundary(53)]));
        } else if !rest.is_empty() {
            rows.push(rest.to_owned());
        }
    }
    rows.push(identity(Some(digest)));
    let advice = match e.reason {
        "peer_history" | "peer_checkpoint" | "peer_sync" | "peer_stall" | "peer_random"
        | "short_send" | "missing_ticket" | "peer_start" => {
            "Start a new session. Report repeated stops."
        }
        "hash_failed" => "Reopen Console from a complete copy of the build.",
        "compiler_stopped" => "Close busy apps and retry. Check for a newer build.",
        "binding_failed" | "local_input" | "event_limit" => {
            "Reconnect the device and check Controls."
        }
        "target_size" | "surface_size" | "target_memory" | "frame_staging" => {
            "Use a smaller window or set MSAA to 1x in Graphics."
        }
        "window" | "event_loop" | "no_window" => "Close other windows and reopen Console.",
        "watchdog" | "stall_limit" => "Close busy apps and retry. Report repeated stops.",
        "adapter" | "software_adapter" | "device" | "device_error" | "gpu_wait"
        | "output_format" | "depth_format" | "hdr_format" | "sky_dimensions"
        | "atlas_dimensions" => "Try another GPU in Graphics or update its driver.",
        "audio_memory" => "Ask the author to reduce the game's audio memory use.",
        "tracker_decode" | "music_decode" => "Ask the author to check the game's music.",
        "frame_memory" | "pose_range" | "camera_range" | "rig_placement" => {
            "Share these details with the game author."
        }
        _ if e.status == "invalid_input" => "Return to My games and check your choices.",
        _ if matches!(e.status, "host_fault" | "unsupported") => {
            "Restart Console. Share details if it stops again."
        }
        _ => "Share these details with the game author.",
    };
    rows.push(advice.into());
    rows
}

fn play_message(e: &super::Failure) -> &'static str {
    match e.reason {
        "guest_error" => "A game script failed.",
        "work_budget" => "The game exceeded its work limit.",
        "memory_budget" => "The game ran out of script memory.",
        "watchdog" => "The game took too long to respond.",
        "stall_limit" => "The game could not keep up with the clock.",
        "missing_callback" => "The game is missing a required function.",
        "invalid_source" => "Console could not load the game script.",
        "local_controls" => "Check Controls. Reset missing keys or pad bindings.",
        "local_capacity" => "Too many players here. Try more Consoles.",
        "frame_memory" => "Scene exceeds the game's graphics memory limit.",
        "bitmap_staging" | "target_memory" => "Not enough display memory. Try a smaller window.",
        "compiler_stopped" => "The Game compiler stopped before play.",
        "session_failed" | "peer_start" => "Console could not run this Game session.",
        "peer_history" => "Console could not keep the match input history.",
        "peer_checkpoint" => "Console could not restore a match checkpoint.",
        "peer_sync" => "Console could not synchronize the match.",
        "peer_stall" => "Console could not advance the match.",
        "peer_random" => "Console could not prepare a private session.",
        "short_send" => "Console could not send a complete message.",
        "missing_ticket" => "Console could not read the session ticket.",
        "hash_failed" => "Console could not identify its own build.",
        "cancelled" => "The game was cancelled.",
        "recording_memory" => "Console ran out of room to prepare the frame.",
        "audio_memory" if e.field == "trackers" => {
            "Not enough memory to prepare the tracker music."
        }
        "audio_memory" => "Not enough memory to start the audio mixer.",
        "tracker_decode" => "Console could not decode the tracker music.",
        "music_decode" => "Console could not play the game's music.",
        "local_input" | "binding_failed" => "Console could not read the local controls.",
        "event_limit" => "Console received too many input events.",
        "adapter" | "software_adapter" => "No compatible graphics adapter was available.",
        "device" => "Console could not open the graphics device.",
        "incomplete_presentation" => "Console could not finish displaying the game.",
        "stale_installation" => "Console could not reuse the previous scene.",
        "mesh_material" | "material_images" | "palette_binding" => {
            "Console could not apply a model's material."
        }
        "device_error" if e.installing_scene => "The GPU failed while loading the scene.",
        "device_error" => "The GPU failed while displaying a frame.",
        "gpu_wait" => "Console failed while waiting for the GPU.",
        "presentation_timeout" => "The display took too long to show a frame.",
        "surface" | "surface_validation" | "surface_lost" => {
            "Console could not draw to the game window."
        }
        "pose_range" | "rig_placement" => "Console could not pose a 3D model.",
        "camera_range" => "Console could not position the camera.",
        "frame_staging" => "Not enough memory to prepare the display frame.",
        "bitmap_resident" => "Not enough memory to load the game images.",
        "sky_dimensions" | "atlas_dimensions" => "A game image is too large for this GPU.",
        "output_format" | "depth_format" | "hdr_format" => {
            "This GPU cannot use the required display format."
        }
        "mesh_staging" | "mesh_resident" => "Not enough memory to load the 3D models.",
        "sky_staging" | "sky_resident" => "Not enough memory to load the sky.",
        "window" | "event_loop" | "no_window" => "Console could not open the game window.",
        "target_size" | "surface_size" => "The window size cannot be used for this view.",
        _ if e.field == "graphics" => "Console could not display the game.",
        _ if e.status == "invalid_input" => "Check the selected session and controls.",
        _ if e.status == "host_fault" => "Console could not complete this operation.",
        _ => "Game stopped. Check cartridge and display settings.",
    }
}

#[cfg(windows)]
fn playtest_disconnect(
    peer: u8,
    confirmed: Option<super::Frame>,
    reason: &str,
) -> Option<&'static str> {
    // The invited host is peer zero even after a seat swap.
    // Without confirmation, the previous build remains resumable.
    macro_rules! advice {
        ($why:literal) => {
            match (peer, confirmed) {
                (0, None) => concat!($why, " Open the cartridge to retry."),
                (0, Some(_)) => concat!($why, " Choose Resume your room."),
                _ => concat!($why, " Rejoin when the host is ready."),
            }
        };
    }
    Some(match reason {
        "window_closed" => advice!("You left the match."),
        "peer_io" => advice!("Connection error."),
        "peer_timeout" => advice!("Connection timed out."),
        "peer_disconnected" => advice!("Connection closed."),
        _ => return None,
    })
}

#[cfg(windows)]
fn peer_message(e: &super::Failure) -> &'static str {
    match e.reason {
        "changed_rom" => "Cartridge changed. Open it again.",
        "incompatible_setup" => "Build, cartridge, rules or seats differ. Retry.",
        "incompatible_context" => match e.field.as_str() {
            "mode" => "Modes differ. Choose matching sessions.",
            "teams" => "Teams differ. Choose matching sessions.",
            "seed" => "Seeds differ. Choose matching sessions.",
            "params" => "Parameters differ. Choose matching sessions.",
            _ => "Match recording lengths and delay ticks.",
        },
        "peer_admission" => "Check the cartridge and session.",
        "late_range" => "Leave a tick after the delayed input.",
        "peer_timeout" => "Connection timed out. Host a new session.",
        "peer_io" => "Connection error. Host a new session.",
        "peer_disconnected" => "Connection closed. Host a new session.",
        "window_closed" => "You left the match. Host a new session.",
        "schema_mismatch" => "Choose a recording with a matching schema.json.",
        "invalid_schema" | "invalid_json" => "Check the recording's schema.json.",
        "recording_length" | "invalid_sample" => {
            "Choose a valid seat recording for this cartridge."
        }
        _ => play_message(e),
    }
}
#[cfg(windows)]
const RECORDING_BYTES: usize = super::SCRIPT_TICKS as usize * super::Sample::BYTE_LEN;
#[cfg(windows)]
fn read_recording<'a>(
    path: &Path,
    budgets: &'a Budgets,
    width: usize,
) -> Result<(Vec<u8>, Vec<u8>, Reservation<'a>)> {
    let error = "Cannot read the seat recording. Choose another file.";
    let missing = "Check schema.json beside the seat recording.";
    let schema = file(&path.with_file_name("schema.json"), "json").map_err(|_| missing)?;
    let input = file(path, "bin").map_err(|_| error)?;
    // Reserve for this file, not 65,535 ticks for every possible local seat.
    let length = input.metadata().map_err(|_| error)?.len();
    if length > (width * RECORDING_BYTES) as u64 {
        return Err(error);
    }
    let limit = length as usize;
    let mut hold = budgets
        .reserve(super::Pool::Temporary, input::JSON_LIMIT + limit + 2)
        .map_err(|_| "Not enough memory for the recording.")?;
    let schema =
        super::files::bounded(schema, "input_schema", input::JSON_LIMIT).map_err(|_| missing)?;
    let bytes = super::files::bounded(input, "inputs", limit).map_err(|_| error)?;
    if bytes.len() != limit {
        return Err(error);
    }
    hold.shrink_to(schema.len() + bytes.len());
    Ok((schema, bytes, hold))
}
