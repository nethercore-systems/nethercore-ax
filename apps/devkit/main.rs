#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(test)]
mod build_tests;
#[path = "../shared/builds/mod.rs"]
pub mod builds;
mod devkit;
mod examples;
#[path = "../shared/launch.rs"]
mod launch;
#[path = "../shared/roster.rs"]
mod roster;
#[path = "../shared/rows.rs"]
mod rows;
#[path = "../shared/surface.rs"]
mod surface;
#[path = "../shared/tickets.rs"]
mod tickets;
mod workshop;

use devkit::{Error, Job};
use examples::EXAMPLES;
use std::{
    env, fmt,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

const SEPARATE_PROJECTS: &str = "Look for an optional tide or fleet folder beside the tools.
Copy the whole folder to a fresh writable folder named work.
Check that work/ax.toml exists.
From the parent of work, run ax-devkit check work out.
Use a fresh output name if out already exists.";

const USAGE: launch::Usage = launch::Usage {
    header: "usage: ax-devkit [COMMAND]
  No arguments                  Open the editor
  -h, --help                    Show this help or use COMMAND --help
  --version                     Show runtime and executable SHA-256",
    commands: &[
        (
            "builds",
            &[" check [--exact DEV_TAG] [--json]", " install [--exact DEV_TAG] [--json]", " list [--json]",
              " select DEV_TAG [--json]", " revert [--json]", " pin PROJECT_DIR DEV_TAG [--json]",
              " unpin PROJECT_DIR [--json]", " remove DEV_TAG [--json]", " run [--project PROJECT_DIR | --exact DEV_TAG] -- [DEVKIT_ARGS...]"],
            "Check reads signed Dev metadata. Install only stages a verified creator kit.
Use a full Dev tag. Select and revert change the default for builds run.
Use --project for a pinned directory or --exact for one staged tag. Neither falls back to the default.
The arguments after -- go to that DevKit unchanged. Use builds run -- to open Workshop.
List shows the offline inventory and choices. Remove only accepts an unused verified build.",
        ),
        ("examples", &[""], "List built-in projects and controls."),
        (
            "types",
            &[""],
            "Print Game editor definitions for ax-game.d.luau.",
        ),
        (
            "validate",
            &[" PROJECT_DIR [--luau-lsp EXECUTABLE] [--json]"],
            "Check saved sources, assets, session and tests without running Game. Supply a trusted analyzer path for Game types.",
        ),
        (
            "qualify",
            &[" PROJECT_DIR"],
            "Run the bound load-time Texture recipes twice and save ax.textureproof if the bytes match.
Export checks this file without running recipes. Console builds and verifies the maps before play.
Use bake mode and script --bake to trade ROM space for a shorter startup.",
        ),
        (
            "script",
            &[" PROJECT_DIR TOOL.luau OUTPUT.axrom [--bake MATERIAL_ID] [--cancel-on-eof]"],
            "Run one trusted project tool and export its edits. TOOL is relative to PROJECT_DIR.
The tool may read and edit ax.toml. Use --bake to generate one named material
from those edits. AX saves after validation and compilation.
Read the JSON result on stdout. With --cancel-on-eof close stdin to cancel.",
        ),
        (
            "copy",
            &[" NAME NEW_DIR"],
            "Copy editable sources to a new folder in the current directory. Use a built-in name from ax-devkit examples.",
        ),
        (
            "try",
            &[" NAME NEW_DIR"],
            "Copy, build and run a bundled project. Windowed examples need Windows.",
        ),
        (
            "export",
            &[" PROJECT_DIR OUTPUT.axrom"],
            "Build a cartridge from the saved project.",
        ),
        (
            "inspect",
            &[" rom FILE.axrom"],
            "Read cartridge metadata without running Game.",
        ),
        (
            "play",
            &[" PROJECT_DIR NEW_DIR"],
            "Open the saved project in a Console window on Windows.
F6 pauses and resumes the test. Use Ctrl+F6 if the game binds F6.",
        ),
        (
            "explore",
            &[" PROJECT_DIR NEW_DIR --scenario NAME --seed N --runs N [--suite FILE.json] [--reduce N]"],
            "Try generated controls for the selected test's ticks and expectations.
Use an unsigned 64-bit seed and 1 to 255 runs. Stop at the first failure.
Save it before a fresh confirmation and up to 24 reduction trials (--reduce 0 to 255).
Create STOP in the new folder to cancel. No pictures or audio are captured.",
        ),
        (
            "peers",
            &[" PROJECT_DIR NEW_DIR --scenario NAME [--suite FILE.json] [--owners 0,1] [--delay-ms N] [--jitter-ms N --seed N] [--loss-at T | --disconnect-at T]"],
            "Run one scenario straight, then as stock loopback Console peers.
Each console receives only its local seat samples. --owners splits dense seats.
Add link delay, seeded jitter, a single lost input or a disconnected link.
The impaired pass is paced and preserves per-direction FIFO. STOP in NEW_DIR cancels.",
        ),
        (
            "test",
            &[" PROJECT_DIR [--suite FILE.json] [--scenario NAME] [--capture] [--paced]"],
            "Run tests.json or choose a suite in the project folder with --suite.
The suite can name a session file. Otherwise use session.json or the preview layout.
Choose one case with --scenario. Add --capture to check all declared frames.
Add --paced to follow the 120 Hz clock. The watchdog stays the same.
Try ax-devkit test study --capture after ax-devkit copy room study.
For runs of the same project in the current directory,
a verified pass or completed mismatch replaces the last complete set,
even for one scenario. A game fault leaves it intact.
The latest partial attempt can remain until the next run reaches staging.
Rename the test folder to keep it across runs.",
        ),
        (
            "check",
            &[" PROJECT_DIR NEW_DIR"],
            "Run 14 neutral ticks and check the first screen without a window or GPU.",
        ),
    ],
    guide: "Use a new folder name in the current directory for NEW_DIR.
For runs of the same project in the current directory,
test keeps the last complete run and may keep one incomplete attempt.
Rename a test folder to keep it.
See ax-devkit test --help.
To check capture, run ax-devkit test p --scenario late --capture
on the Pickup copy below. Its request is in p/frames.json.
Scene record and mode IDs in ax.toml use 1-32 ASCII bytes. Start with
a-z, then use a-z, 0-9, _ or -. For example, use bank_n.

Blender materials
  [meshes] in ax.toml can map sign to sign/mesh.gltf or sign/mesh.glb.
  Export indexed triangles with normals and include UVs for maps.
  For a normal map, AX uses exported tangents or generates missing ones
  from the first UV set. Keep mesh.bin and PNGs beside mesh.gltf.
  Assets > Refresh reloads the material. In draw, ax.mesh(id, world)
  uses its colors, maps and culling. Add {glow = 0.36} as argument 3
  to brighten one painted instance. For a skinned mesh add a clip and seconds
  after the material or nil. Use a unique Blender name to follow key edits.
  Select one glTF material variant per mesh or model in ax.toml:
  [material_variants]
  sign = \"Blue\"
  hull = 2
  Use an exact unique name, or a one-based number for repeated names.
  Omit it for the original assignments. Reopen after editing ax.toml;
  Refresh reloads changed glTF or GLB sources.
  See clips.named and clips.bindings in inspect rom. clip-0 depends on order.
  For attachments use ax.model(id, world, {clips = {Run = seconds}}).
  For blending use ax.sample_pose(id, 'Run', seconds) in draw.
  See docs/luau-reference.md in the AX repository.
  ax-devkit copy flight race
  ax-devkit test race --scenario tie --capture

Intact Blender models
  ax-devkit copy winch dock
  ax-devkit test dock --capture
  [models] in ax.toml keeps the hierarchy, even for a single mesh.
  In draw use ax.model(id, world) or pass {clips = {SwingMotion = seconds},
  nodes = {Freight = {visible = false}}, glow = 0.36} as argument 3.
  Use pose.Lamp for attachments and ax.nodes(id) for the rest hierarchy.
  Use a unique track name or models.assets.crane.clips.bindings in inspect rom.
  Name each moving node. Keep skinned meshes under [meshes].

Pack short effects and music in ax.toml
  [samples]
  fire = 'audio/fire.wav'
  engine = {source='audio/motor.wav', sample_rate=24000, mono=true, loop=[0,24000]}
  [streams]
  harbour = {source='audio/bay.wav', usage='ambience'}
  Run export and inspect rom to see channels, frames and stored sizes.
  A loop ends just before the last number, in output frames. The example
  engine needs one second of sound. In update(), use ax.sound(1, 'fire')
  once per shot and ax.loop(2, 'engine', {gain=0.3, pitch=1.2}) each tick
  while driving. See Pulse for ax.listener and an example bank.toml.
  In update call ax.music(1, 'harbour', {loop=true, gain=0.5}) once,
  then ax.stop_music(1) at round end. Seek and fade use 48 kHz frames.
  Try ax-devkit copy cue band, then ax-devkit test band --scenario encore.
  The scenario names encore.toml in its audio field. Hear case-0/mix.wav
  in the new test folder and check case-0/cues.tsv for playback starts.

Test two sticks and two buttons with rollback
  ax-devkit copy pulse duel
  ax-devkit test duel --scenario dodge
  ax-devkit test duel --scenario bank --capture
In tests.json, axes rows are [tick, slot, action, value]. Use [x,y] for
vectors and one-tick deltas, or an unsigned scalar. Slots start at 1.
In main.luau, --@import hit beam binds the first return value of the
project file beam.luau. Start that file with --@module game 1.

In update(), beam.luau casts a ray and reflects it off a box. See also
  ax-devkit copy queries sensor
  ax-devkit test sensor
Use ax.query_group for named rays and box or capsule sweeps against shared targets.
Use ax.query with \"distance\" for gaps or \"closest\" to include surface points.
For a compound or triangle mesh, hit.part gives the child or face ID.
See the annotated rows and hits in sensor/main.luau.
A single ray, box or capsule query accepts up to 64 targets, excluded IDs
and hits. A ball source allows 16. Ask for 1 hit for the nearest. Check
the second return value for target_limit, exclusion_limit, hit_limit
or budget (shared query scratch exhausted this tick).

Frame the world and HUD in draw()
  ax-devkit copy room study
  ax-devkit test study --scenario finish --capture
Choose the layout with ax.view('grid') before drawing. Place dividers in
view pixels, then call ax.canvas(w,h) for fitted labels. See ROOM.txt
for narrow views, resizing and fractional fit.",
};

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(s) | Self::Publish(s) | Self::Stage(s) => f.write_str(s),
            Self::InvalidFile => f.write_str("choose a regular ROM file"),
            Self::Open(e) => write!(f, "cannot open ROM: {e}"),
            Self::Inspect(e) => write!(f, "{e}"),
            Self::MissingConsole => f.write_str("place the matching ax-console beside ax-devkit"),
            Self::Output(context, e) => write!(f, "cannot write test output ({context}): {e}"),
            Self::Start(path, e) => write!(f, "cannot start ax-console ({}): {e}", path.display()),
            Self::Wait(path, e) => {
                write!(f, "cannot wait for ax-console ({}): {e}", path.display())
            }
            Self::NoReceipt(status, path) => {
                if status.success() {
                    write!(
                        f,
                        "Console exited successfully but did not provide the required receipt"
                    )?;
                } else {
                    write!(
                        f,
                        "Console failed ({status}) without a readable new receipt"
                    )?;
                }
                write!(f, " at {}.", path.display())?;
                if status.code() == Some(2) {
                    write!(f, " Verify the matching ax-console is beside ax-devkit.")?;
                }
                Ok(())
            }
            Self::Child(status, receipt, message) => {
                if let Some(message) = message {
                    writeln!(f, "{message}")?;
                }
                write!(
                    f,
                    "Nethercore AX Console failed ({status}). Check {}",
                    receipt.display()
                )
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum BuildRequest<'a> {
    Check(Option<&'a str>),
    Install(Option<&'a str>),
    List,
    Manage(builds::Action<'a>),
    Run(builds::Choice<'a>, &'a [std::ffi::OsString]),
}

fn build_request(args: &[std::ffi::OsString]) -> Result<BuildRequest<'_>, builds::Error> {
    use BuildRequest::*;
    use builds::{Action::*, Choice, Error::Usage};
    let (action, rest) = args.split_first().ok_or(Usage)?;
    fn text(s: &std::ffi::OsStr) -> Result<&str, builds::Error> {
        s.to_str().ok_or(Usage)
    }
    fn dev_tag(s: &std::ffi::OsStr) -> Result<&str, builds::Error> {
        let tag = text(s)?;
        builds::valid_tag(tag)
            .then_some(tag)
            .ok_or(builds::Error::InvalidTag)
    }
    if action == "run" {
        let split = rest.iter().position(|a| a == "--").ok_or(Usage)?;
        let child = &rest[split + 1..];
        let choice = match &rest[..split] {
            [] => Choice::Default,
            [flag, dir] if flag == "--project" => Choice::Project(Path::new(dir)),
            [flag, tag] if flag == "--exact" => Choice::Exact(dev_tag(tag)?),
            _ => return Err(Usage),
        };
        if let Some(command) = child.first() {
            let public = matches!(command.to_str(), Some("--version" | "-h" | "--help"))
                || USAGE
                    .commands
                    .iter()
                    .any(|(name, _, _)| *name != "builds" && command == *name);
            if !public
                || child.iter().any(|arg| {
                    matches!(
                        arg.to_str(),
                        Some("--ax-compile-worker" | "--workshop" | "--devkit-out")
                    ) || arg.as_encoded_bytes().starts_with(b"--devkit-out=")
                })
            {
                return Err(Usage);
            }
        }
        return Ok(Run(choice, child));
    }
    let params = match rest {
        [flag, args @ ..] | [args @ .., flag] if flag == "--json" => args,
        _ => rest,
    };
    if params.iter().any(|s| s == "--json") {
        return Err(Usage);
    }
    Ok(match (text(action)?, params) {
        ("check", []) => Check(None),
        ("check", [flag, tag]) if flag == "--exact" => Check(Some(text(tag)?)),
        ("install", []) => Install(None),
        ("install", [flag, tag]) if flag == "--exact" => Install(Some(text(tag)?)),
        ("list", []) => List,
        ("select", [tag]) => Manage(Select(dev_tag(tag)?)),
        ("revert", []) => Manage(Revert),
        ("pin", [dir, tag]) => Manage(Pin(Path::new(dir), dev_tag(tag)?)),
        ("unpin", [dir]) => Manage(Unpin(Path::new(dir))),
        ("remove", [tag]) => Manage(Remove(dev_tag(tag)?)),
        _ => return Err(Usage),
    })
}

#[derive(serde::Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum BuildReport {
    MetadataVerified(builds::Checked),
    Staged {
        #[serde(flatten)]
        kit: builds::Installed,
        reused: bool,
    },
    Listed(builds::Listing),
    Selected(builds::Update),
    Reverted(builds::Update),
    Pinned(builds::Update),
    Unpinned(builds::Update),
    Removed(builds::Update),
    Error {
        reason: builds::Error,
        message: String,
    },
}

impl BuildRequest<'_> {
    fn run(self) -> Result<BuildReport, builds::Error> {
        Ok(match self {
            Self::Check(exact) => BuildReport::MetadataVerified(builds::check(exact)?),
            Self::Install(exact) => {
                let (kit, reused) = builds::install(exact)?;
                BuildReport::Staged { kit, reused }
            }
            Self::List => BuildReport::Listed(builds::list()?),
            Self::Manage(action) => {
                use builds::Action::*;
                let update = builds::manage(action)?;
                match action {
                    Select(_) => BuildReport::Selected(update),
                    Revert => BuildReport::Reverted(update),
                    Pin(..) => BuildReport::Pinned(update),
                    Unpin(_) => BuildReport::Unpinned(update),
                    Remove(_) => BuildReport::Removed(update),
                }
            }
            Self::Run(choice, args) => {
                let status = builds::run(choice, args)?;
                // The managed child owns both streams and has already been reaped.
                #[cfg(unix)]
                if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
                    std::process::exit(128 + signal);
                }
                std::process::exit(status.code().unwrap_or(1));
            }
        })
    }
}

fn report_builds(
    result: Result<BuildReport, builds::Error>,
    json: bool,
    out: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    use BuildReport::*;
    let report = result.unwrap_or_else(|reason| Error {
        reason,
        message: reason.to_string(),
    });
    if json {
        serde_json::to_writer(&mut *out, &report)?;
        writeln!(out)?;
    } else {
        match &report {
            MetadataVerified(build) => {
                writeln!(
                    out,
                    "Verified Dev metadata for {} ({})",
                    build.build, build.target
                )?;
                writeln!(out, "Release {}  {}", build.release.id, build.release.url)?;
                writeln!(
                    out,
                    "Kit {} bytes  SHA-256 {}\n{}",
                    build.kit.size, build.kit.sha256, build.kit.url
                )?;
                for (name, app) in &build.applications {
                    writeln!(out, "{name}  SHA-256 {}", app.sha256)?;
                }
                writeln!(out, "No programs downloaded or installed.")?;
            }
            Staged { kit, reused } => {
                let action = if *reused { "Already staged" } else { "Staged" };
                writeln!(
                    out,
                    "{action} {} ({}) in {}",
                    kit.build,
                    kit.target,
                    kit.path.display()
                )?;
                writeln!(
                    out,
                    "No change to the current installation. No programs launched."
                )?;
            }
            Listed(list) => {
                writeln!(out, "AX Dev kits in {}", list.store.display())?;
                if let Some(tag) = &list.selection.default {
                    writeln!(out, "Default {tag}")?;
                }
                if let Some(tag) = &list.selection.previous {
                    writeln!(out, "Previous {tag}")?;
                }
                for (dir, tag) in &list.selection.pins {
                    writeln!(out, "Pinned {tag}  {}", dir.display())?;
                }
                if list.builds.is_empty() {
                    writeln!(out, "No staged builds.")?;
                }
                for entry in &list.builds {
                    match entry {
                        builds::Entry::Staged(kit) => writeln!(
                            out,
                            "Staged {} ({})  {}",
                            kit.build,
                            kit.target,
                            kit.path.display()
                        )?,
                        builds::Entry::Invalid {
                            build,
                            path,
                            message,
                            ..
                        } => writeln!(out, "Invalid {build}  {}  {message}", path.display())?,
                    }
                }
            }
            Selected(update) | Reverted(update) | Pinned(update) | Unpinned(update)
            | Removed(update) => {
                let verb = match &report {
                    Selected(_) => "Selected",
                    Reverted(_) => "Restored",
                    Pinned(_) => "Pinned",
                    Unpinned(_) => "Unpinned",
                    _ => "Removed",
                };
                writeln!(out, "{verb} {}  {}", update.build, update.path.display())?;
                if let Some(project) = &update.project {
                    writeln!(out, "Project {}", project.display())?;
                }
                if !update.changed {
                    writeln!(out, "Already selected. Nothing changed.")?;
                }
            }
            Error { .. } => {}
        }
    }
    if let Error { reason, .. } = report {
        return Err(reason.into());
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<_> = env::args_os().skip(1).collect();
    // Workshop already runs imports in its own bounded disposable host.
    // Keep a single worker reservation and a single cancellation target.
    if let [cmd, project, output, flag] = args.as_slice()
        && cmd == "export"
        && flag == "--workshop"
    {
        #[cfg(windows)]
        launch::attach_cli(true);
        return workshop::import::worker(
            Path::new(project),
            Path::new(output),
            io::stdout().lock(),
        );
    }
    if let [cmd, action, flag] = args.as_slice()
        && cmd == "builds"
        && matches!(
            action.to_str(),
            Some(
                "check"
                    | "install"
                    | "list"
                    | "select"
                    | "revert"
                    | "pin"
                    | "unpin"
                    | "remove"
                    | "run"
            )
        )
        && (flag == "-h" || flag == "--help")
    {
        args.remove(1);
    }
    if let Some(info) = launch::cli_info(&args, USAGE) {
        return Ok(info?);
    }
    #[cfg(windows)]
    launch::attach_cli(!args.is_empty());
    let mut out = io::stdout().lock();
    let job = match args.as_slice() {
        [] => return workshop::run(),
        [cmd, options @ ..] if cmd == "builds" => {
            let result = build_request(options).and_then(BuildRequest::run);
            let json = options
                .iter()
                .take_while(|v| *v != "--")
                .any(|v| v == "--json");
            return report_builds(result, json, &mut out);
        }
        [cmd, project] if cmd == "qualify" => {
            let report = devkit::authoring(|memory| {
                ax_core::cartridge::export::qualify(Path::new(project), memory)
            })?;
            if report.jobs == 0 {
                return Ok(writeln!(
                    out,
                    "No bound load-time materials need qualification."
                )?);
            }
            let noun = if report.jobs == 1 { "job" } else { "jobs" };
            writeln!(
                out,
                "Saved ax.textureproof for {} distinct {noun} after two matching runs.\nEach load used {} work units. Peak temporary reservation {} bytes. Slower run {:.1} ms.",
                report.jobs,
                report.work,
                report.temporary,
                report.slowest.as_secs_f64() * 1000.
            )?;
            if report.slowest > std::time::Duration::from_millis(500) {
                writeln!(
                    out,
                    "Generation took over 500 ms here. For a faster start, reduce the texture size, share a material or bake explicitly."
                )?;
            }
            return Ok(());
        }
        [cmd, options @ ..] if cmd == "script" => return devkit::script::run(options, &mut out),
        [cmd, project, dir, options @ ..] if cmd == "explore" => {
            return devkit::suite::explore::run(
                Path::new(project),
                examples::leaf(dir.to_str().ok_or(USAGE)?)?,
                options,
                &mut out,
            );
        }
        [cmd, project, dir, options @ ..] if cmd == "peers" => {
            return devkit::suite::peers::run(
                Path::new(project),
                examples::leaf(dir.to_str().ok_or(USAGE)?)?,
                options,
                &mut out,
            );
        }
        [cmd, project, options @ ..] if cmd == "test" => {
            let mut suite = None;
            let mut selected = None;
            let mut capture = false;
            let mut paced = false;
            let mut args = options.iter();
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--suite") if suite.is_none() => {
                        suite = Some(args.next().and_then(|s| s.to_str()).ok_or(USAGE)?)
                    }
                    Some("--scenario") if selected.is_none() => {
                        selected = Some(args.next().and_then(|s| s.to_str()).ok_or(USAGE)?)
                    }
                    Some("--capture") if !capture => capture = true,
                    Some("--paced") if !paced => paced = true,
                    _ => return Err(USAGE.into()),
                }
            }
            return Ok(devkit::suite::run(
                Path::new(project),
                suite.unwrap_or(devkit::suite::DEFAULT),
                selected,
                capture,
                paced,
                &mut out,
            )?);
        }
        [cmd, project, options @ ..] if cmd == "validate" => {
            let mut analyzer = None;
            let mut json = false;
            let mut args = options.iter();
            while let Some(arg) = args.next() {
                match arg.to_str() {
                    Some("--luau-lsp") if analyzer.is_none() => {
                        analyzer = Some(Path::new(args.next().ok_or(USAGE)?))
                    }
                    Some("--json") if !json => json = true,
                    _ => return Err(USAGE.into()),
                }
            }
            return devkit::validate::run(Path::new(project), analyzer, json, &mut out);
        }
        [cmd] if cmd == "types" => {
            return Ok(out.write_all(include_bytes!("../../docs/ax-game.d.luau"))?);
        }
        [cmd] if cmd == "examples" => {
            for example in EXAMPLES {
                writeln!(out, "{}: {}", example.name, example.description)?;
            }
            return Ok(writeln!(out, "\n{SEPARATE_PROJECTS}\n\n{USAGE}")?);
        }
        [cmd, kind, path] if cmd == "inspect" && kind == "rom" => {
            let (view, _) = devkit::inspect(Path::new(path), |_| {})?;
            return Ok(writeln!(out, "{view:#}")?);
        }
        [cmd, project, output] if cmd == "export" => {
            Job::export(Path::new(project), Path::new(output))?
        }
        [cmd, arg, dest] if cmd == "copy" || cmd == "try" => {
            let dir = examples::leaf(dest.to_str().ok_or(USAGE)?)?;
            let example = EXAMPLES.iter().find(|e| arg == e.name).ok_or_else(|| {
                format!("unknown example. Run ax-devkit examples.\n{SEPARATE_PROJECTS}")
            })?;
            if cmd == "copy" {
                return Ok(example.copy(dir)?);
            }
            writeln!(out, "{}", example.description)?;
            Job::example(example, dir, usize::MAX)?
        }
        [cmd, project, dest] if cmd == "play" || cmd == "check" => Job::project(
            Path::new(project),
            examples::leaf(dest.to_str().ok_or(USAGE)?)?,
            cmd == "play",
            None,
        )?,
        _ => return Err(USAGE.into()),
    };
    writeln!(out, "{}", job.candidate)?;
    if let Some(receipt) = job.publish()?.map(|mut child| child.wait()).transpose()? {
        writeln!(out, "Receipt: {}", receipt.display())?;
    }
    Ok(())
}

impl std::error::Error for Error {}

fn main() -> ExitCode {
    // Workshop exports also inspect the linked Texture sources.
    ax_core::game::init_compiler();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "ax-devkit: {error}");
            ExitCode::FAILURE
        }
    }
}
