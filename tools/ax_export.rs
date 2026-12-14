mod examples;
mod launch;

use ax_bench::cartridge::export::build;
use examples::EXAMPLES;
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    process::{Command, ExitCode},
};

const USAGE: &str = "usage: ax-export PROJECT_DIR OUTPUT.axrom | inspect rom FILE.axrom | examples | try NAME NEW_DIR | copy NAME NEW_DIR | play PROJECT_DIR NEW_DIR | check PROJECT_DIR NEW_DIR";

fn export(project: &Path, output: &Path) -> Result<(), String> {
    let candidate = build(project)?;
    println!("{}", candidate.report());
    candidate.publish(output)
}

fn play(project: &Path, name: &str, window: bool) -> Result<(), String> {
    let candidate = build(project)?;
    let session = project.join("session.json");
    if !session
        .symlink_metadata()
        .is_ok_and(|m| launch::regular(&m))
    {
        return Err("expected a regular session.json in the project".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(session)
        .and_then(|file| {
            file.take(launch::JSON_LIMIT as u64 + 1)
                .read_to_end(&mut bytes)
        })
        .map_err(|e| format!("cannot read session.json: {e}"))?;
    if bytes.len() > launch::JSON_LIMIT {
        return Err("session.json exceeds the Console limit".into());
    }
    let dir = examples::fresh(name)?;
    examples::write(&dir.join("session.json"), &bytes)?;
    println!("{}", candidate.report());
    candidate.publish(&dir.join("game.axrom"))?;
    player(dir, window)
}

fn player(dir: &Path, window: bool) -> Result<(), String> {
    let exe = env::current_exe()
        .map_err(|e| e.to_string())?
        .with_file_name(format!("ax-console{}", env::consts::EXE_SUFFIX));
    if !exe.symlink_metadata().is_ok_and(|m| launch::regular(&m)) {
        return Err("place the matching ax-console beside ax-export".into());
    }
    let (mode, ticks, input) = if window {
        ("window", "3600", "--split-kbm")
    } else {
        ("run", "14", "--neutral")
    };
    let status = Command::new(exe)
        .current_dir(dir)
        .args([
            mode,
            "game.axrom",
            "--session",
            "session.json",
            "--ticks",
            ticks,
            input,
            "--out",
            "receipt",
        ])
        .status()
        .map_err(|e| format!("cannot start ax-console: {e}"))?;
    if !status.success() {
        return Err(format!(
            "Nethercore AX Console failed ({status}); check {}/receipt/report.json",
            dir.display()
        ));
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [cmd, kind, path] if cmd == "inspect" && kind == "rom" => {
            let path = Path::new(path);
            if !path.symlink_metadata().is_ok_and(|m| launch::regular(&m)) {
                return Err("choose a regular ROM file".into());
            }
            let file = fs::File::open(path).map_err(|e| format!("cannot open ROM: {e}"))?;
            let view = ax_bench::cartridge::inspect(file).map_err(|e| e.to_string())?;
            writeln!(std::io::stdout().lock(), "{view:#}").map_err(|e| e.to_string())
        }
        [project, output] => export(Path::new(project), Path::new(output)),
        [cmd] if cmd == "examples" => {
            for example in EXAMPLES {
                println!("{}: {}", example.name, example.description);
            }
            println!("{USAGE}");
            Ok(())
        }
        [cmd, arg, dest] => {
            let name = dest.to_str().ok_or(USAGE)?;
            match cmd.to_str() {
                Some("copy" | "try") => {
                    let example = EXAMPLES
                        .iter()
                        .find(|e| arg == e.name)
                        .ok_or("unknown example; run ax-export examples")?;
                    example.copy(name)?;
                    if cmd == "try" {
                        println!("{}", example.description);
                        let dir = Path::new(name);
                        export(dir, &dir.join("game.axrom"))?;
                        player(dir, example.window)?;
                    }
                    Ok(())
                }
                Some("play" | "check") => play(Path::new(arg), name, cmd == "play"),
                _ => Err(USAGE.into()),
            }
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ax-export: {error}");
            ExitCode::FAILURE
        }
    }
}
