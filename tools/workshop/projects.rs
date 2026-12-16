//! The trusted shell consumes one request after protected delivery. No project
//! code, handles or filesystem paths are passed into the Workshop VM.
use super::{App, Result};
use crate::{
    devkit::{Console, Error, Job},
    examples::{self, EXAMPLES},
    launch,
};
use mlua::{Lua, Nil, Table};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) fn catalog(lua: &Lua) -> mlua::Result<Table> {
    let list = lua.create_table()?;
    for e in EXAMPLES {
        let item = lua.create_table()?;
        item.set("name", e.name)?;
        item.set("capability", e.capability)?;
        item.set("description", e.description)?;
        item.set("window", e.window)?;
        let files = lua.create_table()?;
        for (name, bytes) in e.sources() {
            let file = lua.create_table()?;
            file.set("name", name)?;
            file.set("source", lua.create_string(bytes)?)?;
            files.push(file)?;
        }
        item.set("files", files)?;
        list.push(item)?;
    }
    Ok(list)
}

pub(super) struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new() -> Result<Self> {
        let mut bytes = [0; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| "Cannot allocate preview folder")?;
        let id = u128::from_be_bytes(bytes);
        let path = std::env::temp_dir().join(format!("ax-preview-{id:032x}"));
        launch::create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Field order matters: reap the process before deleting its working directory.
pub(super) struct Preview(pub Console, pub Scratch);

fn outcome(path: &Path) -> Result<String> {
    let data: serde_json::Value = serde_json::from_reader(fs::File::open(path)?.take(64 << 10))?;
    Ok(match data["reason"].as_str() {
        Some("window_closed") => "Stopped".into(),
        Some(reason) => format!(
            "Console: {} / {reason}",
            data["field"].as_str().unwrap_or("Game")
        ),
        None => match data["result"]["outcome"]["values"].as_object() {
            Some(scores) => format!(
                "Scores: {}",
                scores
                    .values()
                    .map(|s| s.to_string())
                    .collect::<Vec<_>>()
                    .join(" / ")
            ),
            None => "Run complete".into(),
        },
    })
}

impl App {
    pub(super) fn poll(&mut self) -> Result<()> {
        let Some(Preview(child, _stage)) = &mut self.play else {
            return Ok(());
        };
        let result = match child.poll() {
            Ok(None) => return Ok(()),
            Ok(Some(path)) | Err(Error::Child(_, Some(path))) => outcome(&path),
            Err(e) => Err(e.into()),
        };
        self.finish(&result.unwrap_or_else(|e| e.to_string()))
    }

    fn finish(&mut self, message: &str) -> Result<()> {
        self.play.take();
        self.state.set("running", false)?;
        self.state.set("capture", Nil)?;
        self.state.set("focus", "run")?;
        self.state.set("message", message)?;
        Ok(())
    }

    pub(super) fn serve(&mut self, base: &Path) -> Result<Option<PathBuf>> {
        let Some(op) = self.state.get::<Option<String>>("request")? else {
            return Ok(None);
        };
        self.state.set("request", Nil)?;
        let selected = self.state.get::<Option<usize>>("example")?;
        let example = selected
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| EXAMPLES.get(i));
        let project = self.project.clone().ok_or("Open a project first");
        match op.as_str() {
            "stop" => self.finish("Stopped")?,
            "run" | "check" => {
                self.finish("")?;
                let stage = Scratch::new()?;
                let dir = stage.0.join("run");
                let job = if selected.is_some() {
                    Job::example(example.ok_or("Select an example")?, &dir)?
                } else {
                    let root = project?.root().map_err(|e| e.detail)?;
                    Job::project(&root, &dir, op == "run")?
                };
                self.play = Some(Preview(job.publish()?.ok_or("Missing preview")?, stage));
                self.state.set("running", true)?;
                self.state.set("focus", "stop")?;
            }
            "copy" => {
                if self.state.get::<bool>("dirty")? {
                    return Err("Save changes before opening a copy".into());
                }
                let name = self.state.get::<String>("folder")?;
                let path = base.join(examples::leaf(&name)?);
                example.ok_or("Select an example")?.copy(&path)?;
                return Ok(Some(path));
            }
            "source" => {
                let text = project?.entry().map_err(|e| e.detail)?;
                self.state.set("source", text)?;
                self.state.set("panel", "source")?;
                self.state.set("focus", "back")?;
            }
            "saveLine" => {
                let before = self.state.get::<String>("source")?;
                let text = self.state.get::<String>("candidate")?;
                project?.save_entry(&before, &text).map_err(|e| e.detail)?;
                self.state.set("source", text)?;
                self.state.set("candidate", Nil)?;
                self.state.set("typing", Nil)?;
                self.state.set("message", "Saved main.luau")?;
            }
            _ => return Err("Unknown Workshop command".into()),
        }
        Ok(None)
    }
}
