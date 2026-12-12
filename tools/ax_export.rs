use ax_bench::cartridge::export::build;
use std::{env, path::Path, process::ExitCode};

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let (Some(project), Some(output), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: ax-export PROJECT_DIR OUTPUT.axrom".into());
    };
    let candidate = build(Path::new(&project))?;
    println!("{}", candidate.report());
    candidate.publish(Path::new(&output))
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
