//! A single disposable, headless invocation. Only a named script gets a grant.
use super::{DIAGNOSTIC, IMPORT_TIMEOUT};
use ax_core::cartridge::export::{
    Diagnostic,
    document::script::{Command, Receipt},
    import_memory,
};
use serde_json::json;
use std::{
    ffi::OsString,
    io::{self, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

fn invoke(args: &[OsString]) -> Result<Receipt, Diagnostic> {
    let [project, file, output, options @ ..] = args else {
        return Err(
            "Supply PROJECT_DIR TOOL.luau OUTPUT.axrom. See ax-devkit script --help.".into(),
        );
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let mut options = options.iter();
    let mut bake = None;
    let mut on_eof = false;
    while let Some(option) = options.next() {
        if option == "--cancel-on-eof" && !on_eof {
            on_eof = true;
        } else if option == "--bake" && bake.is_none() {
            let id = options
                .next()
                .and_then(|s| s.to_str())
                .filter(|id| ax_core::cartridge::valid_id(id))
                .ok_or("Supply a material ID after --bake.")?;
            bake = Some(id);
        } else {
            return Err("Unknown or repeated option. See ax-devkit script --help.".into());
        }
    }
    if on_eof {
        let signal = cancel.clone();
        std::thread::Builder::new()
            .spawn(move || {
                let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
                signal.store(true, Ordering::Release);
            })
            .map_err(|_| "Cannot watch the cancellation pipe.")?;
    }
    // Like Workshop's importer this command exits after a single job. Keep
    // the host limit alive through the compiler and the publication step.
    let memory = import_memory()
        .filter(|&n| n > 0)
        .ok_or("Cannot measure available memory.")?;
    let Some(_worker) = ax_core::game::limit_worker(IMPORT_TIMEOUT.as_secs(), memory) else {
        return Err("Cannot bound the authoring process. Check host resources and retry.".into());
    };
    Command {
        file: file.to_str().ok_or("Use a UTF-8 tool name.")?,
        memory,
        bake,
        deadline: Instant::now() + IMPORT_TIMEOUT,
        cancel,
    }
    .run(Path::new(project), Path::new(output))
}

pub(crate) fn run(
    args: &[OsString],
    out: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error>> {
    let result = invoke(args);
    let report = match &result {
        Ok(receipt) => json!({"version": 1, "ok": true, "build": receipt}),
        Err(issue) => json!({
            "version": 1, "ok": false, "saved": issue.code == "saved_without_rom",
            "error": {
                "code": issue.code, "context": issue.context, "record": issue.record, "field": issue.field,
                "detail": &issue.detail[..issue.detail.floor_char_boundary(DIAGNOSTIC)]
            }
        }),
    };
    serde_json::to_writer(&mut *out, &report)?;
    writeln!(out)?;
    result
        .map(|_| ())
        .map_err(|_| "Script failed. See the JSON report.".into())
}
