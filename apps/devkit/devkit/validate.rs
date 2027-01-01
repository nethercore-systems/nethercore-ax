//! Saved-project diagnostics. The optional analyzer sees only validated,
// reachable Game sources in a private working directory, never the project.
use super::{Scratch, exists, input, launch, session_file, suite};
use ax_core::cartridge::export::{self, AnalysisFile, Diagnostic};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Serialize)]
struct Finding {
    #[serde(skip_serializing_if = "Option::is_none")]
    shader: Option<Box<ax_core::cartridge::shader::ShaderIssue>>,
    code: String,
    location: String,
    detail: String,
}

#[derive(Serialize, Default)]
struct Report {
    errors: Vec<Finding>,
    warnings: Vec<Finding>,
    skipped: Vec<String>,
}

impl Report {
    fn error(&mut self, code: &str, at: &str, detail: impl ToString) {
        self.errors.push(Finding {
            code: code.into(),
            shader: None,
            location: at.into(),
            detail: detail.to_string(),
        });
    }

    fn project(&mut self, problem: Diagnostic, session: &str) {
        if let Some(shader) = problem.shader {
            self.errors.push(Finding {
                code: format!("shader.{}", shader.phase),
                location: shader.location(),
                detail: problem.detail,
                shader: Some(shader),
            });
            return;
        }
        let location = match problem.context {
            Some("samples" | "streams" | "trackers") => problem.field.as_deref(),
            Some(context) => Some(context),
            None if problem.code == "session" => Some(session),
            None => problem.record.as_deref(),
        };
        self.error(problem.code, location.unwrap_or("ax.toml"), problem.detail);
    }

    fn print(&self, out: &mut impl Write, json: bool) -> Result<()> {
        if json {
            serde_json::to_writer(&mut *out, self)?;
            writeln!(out)?;
        } else {
            for (kind, list) in [("error", &self.errors), ("warning", &self.warnings)] {
                for finding in list {
                    writeln!(
                        out,
                        "{}: {kind} [{}] {}",
                        finding.location, finding.code, finding.detail
                    )?;
                }
            }
            for reason in &self.skipped {
                writeln!(out, "Skipped {reason}")?;
            }
            writeln!(
                out,
                "{} errors, {} warnings. Export and run tests to check the finished cartridge.",
                self.errors.len(),
                self.warnings.len()
            )?;
        }
        if !self.errors.is_empty() {
            return Err("project validation failed".into());
        }
        Ok(())
    }
}

fn session(root: &Path, file: &str) -> Result<ax_core::game::Context> {
    let data = input(root, file, launch::SESSION_LIMIT)?;
    let launch::Object(session): launch::Object<launch::Session> = serde_json::from_slice(&data)?;
    session
        .into_start(data.len())
        .map(|(context, _)| context)
        .map_err(|error| {
            format!(
                "{}: {}",
                error.field,
                error.detail.as_deref().unwrap_or("invalid roster")
            )
            .into()
        })
}

pub fn run(root: &Path, analyzer: Option<&Path>, json: bool, out: &mut impl Write) -> Result<()> {
    let mut report = Report::default();
    let tests = if exists(root, suite::DEFAULT) {
        match suite::Specification::saved(root) {
            Ok(spec) => Some(spec),
            Err(error) => {
                report.error("tests", suite::DEFAULT, error);
                None
            }
        }
    } else {
        None
    };
    // Play and Check always use the project's own session or preview. A suite
    // can additionally require a different roster, even when both files exist.
    let primary = session_file(root, None);
    let session_name = primary.unwrap_or("preview");
    let separate = tests
        .as_ref()
        .and_then(suite::Specification::session)
        .filter(|file| Some(*file) != primary);
    let mut read = |file: &str| match session(root, file) {
        Ok(context) => Some(context),
        Err(error) => {
            report.error("session", file, error);
            None
        }
    };
    let default = primary.and_then(&mut read);
    let default_ok = primary.is_none() || default.is_some();
    let roster = separate.and_then(read);
    let checks = export::validate(root, default, analyzer.is_some());
    match checks.game {
        Err(problem) => {
            report.error("compile", "main.luau", problem);
            report
                .skipped
                .push("type checking because the Game could not link.".into());
        }
        Ok(files) => {
            if let Some(path) = analyzer {
                if let Err(error) = analyze(path, files, &mut report) {
                    report.error("analyzer", "luau-lsp", error);
                }
            } else {
                report.skipped.push(
                    "Luau analysis. Supply --luau-lsp with the path to the trusted executable."
                        .into(),
                );
            }
        }
    }
    if let Some(spec) = &tests {
        let declarations = checks.project.as_ref().ok();
        let session = declarations.and_then(|data| {
            if let Some(file) = separate {
                let context = roster.as_ref()?;
                if let Err(issue) = data.check_session(context) {
                    report.project(issue, file);
                    return None;
                }
                Some((file, context))
            } else {
                (default_ok && !data.issues.iter().any(|issue| issue.code == "session"))
                    .then_some((session_name, &data.session))
            }
        });
        if session.is_none() {
            report.skipped.push(
                "scenario seats and expectations because the session could not be resolved.".into(),
            );
        }
        if let Err(error) = suite::validate(root, spec, declarations, session) {
            report.error("tests", suite::DEFAULT, error);
        }
    }
    match checks.project {
        Err(issue) => {
            report.project(issue, session_name);
            report
                .skipped
                .push("asset and layout checks that need valid declarations.".into());
        }
        Ok(data) => {
            for issue in data.issues {
                report.project(issue, session_name);
            }
            for detail in data.warnings {
                report.warnings.push(Finding {
                    code: "import".into(),
                    shader: None,
                    location: "ax.toml".into(),
                    detail,
                });
            }
        }
    }
    report.print(out, json)
}

fn analyze(path: &Path, files: Vec<AnalysisFile>, report: &mut Report) -> Result<()> {
    if !path.is_absolute() && path.components().count() == 1 {
        return Err("give the full path to a trusted luau-lsp executable".into());
    }
    let executable = path.canonicalize()?;
    #[cfg(windows)]
    if !executable
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err("supply the luau-lsp.exe binary".into());
    }
    let scratch = Scratch::new()?;
    let game = scratch.0.join("game");
    launch::create(&game)?;
    let mut names = BTreeMap::new();
    for file in files {
        let name = format!("ax-{}", file.name);
        fs::write(game.join(&name), &file.text)?;
        names.insert(name, file);
    }
    fs::write(
        scratch.0.join("ax-game.d.luau"),
        include_bytes!("../../../docs/ax-game.d.luau"),
    )?;
    let log = scratch.0.join("diagnostics");
    let budget = export::import_memory().ok_or("host memory unavailable")?;
    let output = fs::File::create_new(&log)?;
    let mut child = Command::new(executable)
        .current_dir(&scratch.0)
        .args([
            "analyze",
            "--platform=standard",
            "--definitions=@AX=ax-game.d.luau",
            "./game",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(output.try_clone()?)
        .spawn()?;
    let started = Instant::now();
    let wake = super::ExitWake::new(&child);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None)
                if started.elapsed() < super::IMPORT_TIMEOUT
                    && output.metadata().is_ok_and(|m| m.len() <= budget as u64) =>
            {
                wake.pause(&child);
            }
            result => {
                let _ = child.kill();
                let _ = child.wait();
                result?;
                if output.metadata()?.len() > budget as u64 {
                    return Err("Luau diagnostics exceed available host memory".into());
                }
                return Err("Luau analysis timed out".into());
            }
        }
    };
    drop(output);
    let bytes = input(&scratch.0, "diagnostics", budget)?;
    let log = std::str::from_utf8(&bytes)?;
    let before = report.errors.len();
    // 1.71.0 announces the supplied definitions even for a clean project.
    // A silent or incompatible executable must not attest to a clean check.
    if !log
        .lines()
        .any(|s| s.starts_with("[INFO] Loading definitions file: @AX "))
    {
        let cause = log
            .lines()
            .find(|line| !line.is_empty() && !line.starts_with("[INFO]"))
            .unwrap_or("no AX definitions reported");
        return Err(format!(
            "Luau analysis unavailable ({status}). Check that luau-lsp --version prints 1.71.0. {cause}"
        )
        .into());
    }
    let mut lines = log.lines().peekable();
    while let Some(line) = lines.next() {
        if line.is_empty() || line.starts_with("[INFO]") {
            continue;
        }
        if let Some((path, rest)) = line.split_once('(')
            && let Some((position, message)) = rest.split_once("): ")
            && let Some((row, col)) = position.split_once(',')
            && let (Ok(row), Ok(col)) = (row.parse(), col.parse())
            && let Some((kind, detail)) = message.split_once(": ")
            && let Some(file) = names.get(path.rsplit(['/', '\\']).next().unwrap())
        {
            let (row, col) = file.location(row, col);
            // Structural type errors can continue on subsequent lines.
            let mut detail = detail.trim_end().to_owned();
            while let Some(next) = lines.next_if(|s| !s.starts_with('[') && !s.contains("): ")) {
                detail.push('\n');
                detail.push_str(next);
            }
            let finding = Finding {
                code: format!("luau.{kind}"),
                shader: None,
                location: format!("{}:{row}:{col}", file.name),
                detail,
            };
            if kind.ends_with("Error") {
                report.errors.push(finding);
            } else {
                report.warnings.push(finding);
            }
        } else {
            report.error("analyzer", "luau-lsp", line);
        }
    }
    if !status.success() && (status.code() != Some(1) || report.errors.len() == before) {
        return Err(format!("analysis did not finish ({status})").into());
    }
    Ok(())
}
