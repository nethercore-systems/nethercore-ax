//! Run one explicitly selected document tool in a fresh Editor VM.
//! The script can edit in memory. Only the caller can publish its result.
use super::super::{bake, build_document, limited_input, publication, workspace};
use super::{Access, Diagnostic, HostVm, Inputs, Meter, Project, SourceLimits, Work, project_root};
use crate::cartridge::{budget::Budgets, generation};
use mlua::{Value, chunk::ChunkMode};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

// A script gets the normal nil, diagnostic reply. Do not publish its earlier
// edits if it ignores that reply or replaces the error with its own message.
pub(super) type Refusal = Rc<RefCell<Option<Diagnostic>>>;

pub struct Command<'a> {
    pub file: &'a str,
    pub bake: Option<&'a str>,
    pub memory: usize,
    pub deadline: Instant,
    pub cancel: Arc<AtomicBool>,
}

#[derive(serde::Serialize)]
pub struct Receipt {
    pub saved: bool,
    pub rom_bytes: usize,
    pub rom_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bake: Option<Product>,
}

#[derive(serde::Serialize)]
pub struct Product {
    pub material: String,
    pub revision: String,
}

impl Command<'_> {
    fn ready(&self) -> Result<(), Diagnostic> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(Diagnostic::new(
                "cancelled",
                "Authoring cancelled before publication.",
            ));
        }
        if Instant::now() >= self.deadline {
            return Err(Diagnostic::new(
                "timeout",
                "Authoring timed out before publication.",
            ));
        }
        Ok(())
    }

    fn execute(&self, project: &Project, source: &str) -> Result<(), Diagnostic> {
        self.ready()?;
        let fail = |e: mlua::Error| Diagnostic::new("script", e.to_string());
        let vm = HostVm::guarded(
            self.memory,
            Rc::new(Meter::budget(u32::MAX)),
            self.deadline.saturating_duration_since(Instant::now()),
            Some(self.cancel.clone()),
        )
        .map_err(fail)?;
        let (vm, _lease) = project
            .bind(Project::environment(vm).map_err(fail)?, Access::Edit)
            .map_err(fail)?;
        let first = Refusal::default();
        let result = vm.run(|lua| {
            lua.set_app_data(first.clone());
            let value = lua
                .load(source)
                .set_name(format!("@{}", self.file))
                .set_mode(ChunkMode::Text)
                .call::<mlua::MultiValue>(())?;
            if !value.is_empty() && !matches!(value.front(), Some(Value::Boolean(true))) {
                return Err(mlua::Error::runtime(
                    "Tool did not accept the edit. Return true or no values.",
                ));
            }
            Ok(())
        });
        if let Some(issue) = first.take() {
            return Err(issue);
        }
        result.map_err(fail)
    }

    fn bake(
        &self,
        doc: &super::Buffer,
        limits: SourceLimits,
        text: &mut Arc<str>,
    ) -> Result<Option<Product>, Diagnostic> {
        let Some(id) = self.bake else { return Ok(None) };
        // Use the current host grant. Leave room for compilation, the
        // checked document, and the native copy of the VM's output.
        let room = workspace().min(self.memory);
        let pools = Budgets::new(room);
        let mut load = generation::Load::new(
            &pools,
            generation::Limits {
                records: 1,
                work: u32::MAX,
                heap: room / 2,
                watchdog: self.deadline.saturating_duration_since(Instant::now()),
            },
            self.cancel.clone(),
        );
        let (revision, updated) =
            bake::stage_edit(&doc.root, id, limits, &doc.saved, text, &mut load)?;
        *text = updated.into();
        Ok(Some(Product {
            material: id.into(),
            revision,
        }))
    }

    /// Use the supplied host limits for this process only. No window, device,
    /// project discovery or Game execution is involved.
    pub fn run(&self, root: &Path, output: &Path) -> Result<Receipt, Diagnostic> {
        self.ready()?;
        // Tool filenames are host paths, not cartridge identifiers.
        let file = self.file.replace(std::path::MAIN_SEPARATOR, "/");
        if !file.ends_with(".luau")
            || file.split('/').any(|part| {
                part.is_empty()
                    || part.contains([':', '\\'])
                    || part.ends_with(['.', ' '])
                    || crate::cartridge::device_name(part)
            })
        {
            let mut issue = Diagnostic::new(
                "scope",
                "Choose a project-relative Luau tool such as tools/edit.luau.",
            );
            issue.field = Some(Diagnostic::address(self.file).into_owned());
            return Err(issue);
        }
        publication::output_file(output).map_err(|e| Diagnostic::new("output", e))?;
        let root = project_root(root)?;
        let limits = SourceLimits::from(self.memory).bounded();
        let ((candidate, changed, bake), inputs) =
            Inputs::record(&root, Some(self.cancel.clone()), || {
                let source = limited_input(&root, &file, limits.code_bytes)?;
                let project = Project::open_tool(
                    root.clone(),
                    limits,
                    self.memory,
                    Some(self.cancel.clone()),
                )?;
                self.execute(&project, &source)?;
                drop(source);
                self.ready()?;
                let mut doc = project.0.borrow_mut();
                let mut next = doc.versions[doc.cursor].clone();
                let product = self.bake(&doc, limits, &mut next)?;
                self.ready()?;
                doc.validate(
                    &next,
                    Work {
                        cancel: Some(&self.cancel),
                        meter: None,
                    },
                    true,
                )?;
                let candidate = build_document(&root, limits, &next)
                    .map_err(|e| Diagnostic::new("compile", e))?;
                let edited = next != doc.saved;
                drop(doc);
                let changed = edited.then_some((project, next));
                Ok::<_, Diagnostic>((candidate, changed, product))
            })
            .map_err(|issue| self.ready().err().unwrap_or(issue))?;
        let mut saved = false;
        candidate
            .publish_after(output, || {
                inputs.verify_with_cancel(&root, limits, Some(&self.cancel))?;
                self.ready().map_err(|e| e.detail)?;
                if let Some((project, text)) = changed {
                    // Recheck the saved document *after* the potentially slow
                    // asset scan. Cancellation wins until the first replace.
                    project
                        .0
                        .borrow()
                        .publish(&text, || self.ready())
                        .map_err(|e| e.detail)?;
                    saved = true;
                }
                Ok(())
            })
            .map_err(|why| {
                if saved {
                    Diagnostic::new(
                        "saved_without_rom",
                        format!("Saved ax.toml. Retry export. {why}"),
                    )
                } else {
                    self.ready()
                        .err()
                        .unwrap_or_else(|| Diagnostic::new("publish", why))
                }
            })?;
        Ok(Receipt {
            saved,
            bake,
            rom_bytes: candidate.bytes().len(),
            rom_sha256: format!("{:x}", Sha256::digest(candidate.bytes())),
        })
    }
}
