//! Synchronous authoring operations. Only a published, fresh stage can launch Game.
use crate::{examples, launch};
use ax_bench::cartridge::{
    self,
    export::{Build, build},
};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
};

#[derive(Debug)]
pub enum Error {
    Build(String),
    Publish(String),
    Stage(String),
    Open(io::Error),
    InvalidFile,
    Inspect(cartridge::RomError),
    MissingConsole,
    Start(io::Error),
    Child(ExitStatus, Option<PathBuf>),
}

pub fn inspect(path: &Path) -> Result<serde_json::Value, Error> {
    if !path.symlink_metadata().is_ok_and(|m| launch::regular(&m)) {
        return Err(Error::InvalidFile);
    }
    cartridge::inspect(fs::File::open(path).map_err(Error::Open)?).map_err(Error::Inspect)
}

pub struct Job<'a> {
    pub candidate: Build,
    output: PathBuf,
    play: Option<(&'a Path, bool)>,
}

impl<'a> Job<'a> {
    pub fn export(project: &Path, output: &Path) -> Result<Self, Error> {
        Ok(Self {
            candidate: build(project).map_err(Error::Build)?,
            output: output.to_owned(),
            play: None,
        })
    }

    pub fn example(example: &examples::Example, name: &'a str) -> Result<Self, Error> {
        example.copy(name).map_err(Error::Stage)?;
        let dir = Path::new(name);
        Self::stage(dir, example.window, build(dir).map_err(Error::Build)?)
    }

    pub fn project(project: &Path, name: &'a str, window: bool) -> Result<Self, Error> {
        let candidate = build(project).map_err(Error::Build)?;
        let session = project.join("session.json");
        if !session
            .symlink_metadata()
            .is_ok_and(|m| launch::regular(&m))
        {
            return Err(Error::Stage(
                "expected a regular session.json in the project".into(),
            ));
        }
        let mut bytes = Vec::new();
        fs::File::open(session)
            .and_then(|file| {
                file.take(launch::JSON_LIMIT as u64 + 1)
                    .read_to_end(&mut bytes)
            })
            .map_err(|e| Error::Stage(format!("cannot read session.json: {e}")))?;
        if bytes.len() > launch::JSON_LIMIT {
            return Err(Error::Stage(
                "session.json exceeds the Console limit".into(),
            ));
        }
        let dir = examples::fresh(name).map_err(Error::Stage)?;
        examples::write(&dir.join("session.json"), &bytes).map_err(Error::Stage)?;
        Self::stage(dir, window, candidate)
    }

    fn stage(dir: &'a Path, window: bool, candidate: Build) -> Result<Self, Error> {
        Ok(Self {
            candidate,
            output: dir.join("game.axrom"),
            play: Some((dir, window)),
        })
    }

    pub fn publish(self) -> Result<Option<PathBuf>, Error> {
        self.candidate
            .publish(&self.output)
            .map_err(Error::Publish)?;
        self.play
            .map(|(dir, window)| console(dir, window))
            .transpose()
    }
}

fn console(dir: &Path, window: bool) -> Result<PathBuf, Error> {
    // The installation directory is trusted, not the project or PATH.
    let exe = env::current_exe()
        .map_err(Error::Start)?
        .with_file_name(format!("ax-console{}", env::consts::EXE_SUFFIX));
    if !exe.symlink_metadata().is_ok_and(|m| launch::regular(&m)) {
        return Err(Error::MissingConsole);
    }
    let (mode, ticks, input) = if window {
        ("window", "3600", "--split-kbm")
    } else {
        ("run", "14", "--neutral")
    };
    let status = Command::new(exe)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .args([
            mode,
            "game.axrom",
            "--session",
            "session.json",
            "--ticks",
            ticks,
            input,
            launch::DEVKIT_OUT,
            "receipt",
        ])
        .status()
        .map_err(Error::Start)?;
    let receipt = dir.join("receipt/report.json");
    let present = receipt
        .symlink_metadata()
        .is_ok_and(|m| launch::regular(&m));
    if !status.success() || !present {
        return Err(Error::Child(status, present.then_some(receipt)));
    }
    Ok(receipt)
}
