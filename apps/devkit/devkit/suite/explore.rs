//! Generate ordinary input cases. Console remains the sole gameplay oracle.
use super::*;
use crate::USAGE;
use std::ffi::OsString;
use tempfile::TempDir;

type ResultOf<T> = Result<T, Box<dyn std::error::Error>>;

pub(super) struct Trial {
    stop: PathBuf,
    pub(super) commands: Vec<String>,
    pub(super) message: String,
    pub(super) corrected: bool,
    failure: Option<Value>,
}

impl Trial {
    pub(super) fn check_cancel(&self) -> Result<(), Error> {
        if !matches!(self.stop.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return Err(Error::Stage("Exploration cancelled".into()));
        }
        Ok(())
    }

    // Match an observed failure, never an exit code alone. Input and schedule
    // hashes change under reduction. They stay in the original Console report.
    pub(super) fn record(&mut self, receipt: &str, report: &Value, difference: &Value) {
        let id = &report["identity"];
        self.failure.get_or_insert_with(|| {
            // Smoke draws restart view numbering for each display. The last
            // attempted group owns the failing view, even on a partial draw.
            let limits = &report["limits"];
            let slots = limits["draw_groups"]
                .as_array()
                .and_then(|g| g.last())
                .map(|g| &g["slots"]);
            json!({
                "pass":receipt, "status":report["status"], "phase":report["phase"],
                "tick":report["failed_tick"], "reason":report["reason"], "field":report["field"],
                "line":report["game_line"], "detail":report["detail"], "difference":difference,
                "view":limits["draw_breakdown"].as_array().map(Vec::len), "draw_slots":slots,
                "rom":id["rom_sha256"], "player":id["player_sha256"],
                "session":id["session_file_sha256"], "schema":id["schema_file_sha256"]
            })
        });
    }
}

struct Search {
    tests: Tests,
    output: PathBuf,
    seed: u64,
    run: u8,
    stride: u16,
    corrected: usize,
}

struct Failure {
    scratch: TempDir,
    run: Run,
    key: Value,
    scenario: Vec<u8>,
    metadata: Vec<u8>,
}

impl Failure {
    fn save(self, output: &Path, name: &str) -> ResultOf<()> {
        self.run.verify()?;
        let dir = &self.run.dir;
        let commands = &self.run.exploration.as_ref().unwrap().commands;
        examples::write(dir, "failure.json", &self.metadata)?;
        examples::write(dir, "scenario.json", &self.scenario)?;
        examples::write(
            dir,
            "rerun.txt",
            format!("{}\n", commands.join("\n")).as_bytes(),
        )?;
        let folder = output.join(name);
        launch::create(&folder)?;
        fs::rename(dir, folder.join("run"))?;
        self.scratch.close()?;
        Ok(())
    }
}

impl Search {
    // Each event is one moment across all seats. Original indices determine
    // both time and values, so a deletion never rerolls any surviving action.
    fn generate(&mut self, events: &[u8]) {
        let suite = &mut self.tests.suite;
        let Object(case) = &mut suite.scenarios[0];
        case.held.fill(0);
        case.changes.clear();
        case.axes.clear();
        let allowed = u64::MAX
            .checked_shr(64 - suite.buttons.len() as u32)
            .unwrap_or(0);
        let actions = self.tests.build.actions().unwrap().declarations();
        let mut previous = case.held.clone();
        for &index in events {
            let tick = u16::from(index) * self.stride;
            let mut row = Vec::with_capacity(case.held.len());
            for slot in 1..=case.held.len() as u8 {
                let random = Sha256::new()
                    .chain_update(b"AX explore 1")
                    .chain_update(self.seed.to_le_bytes())
                    .chain_update([self.run, index, slot])
                    .finalize();
                // Lead with a chord, hold, then release. Later runs start
                // from varied positions even for very short scenarios.
                let opening = self.run == 1 && index == 0;
                let release = self.run == 1 && index == 1;
                row.push(if opening {
                    allowed
                } else if release {
                    0
                } else {
                    u64::from_le_bytes(random[..8].try_into().unwrap()) & allowed
                });
                let mut choices = random[8..].iter();
                for (name, kind) in actions {
                    if *kind == ActionKind::Button {
                        continue;
                    }
                    // At most two scalars, two sticks and two displacements.
                    let choice = *choices.next().unwrap();
                    let value = match kind {
                        ActionKind::Scalar => {
                            ValueAtTick::Scalar(if opening || !release && choice % 2 == 1 {
                                u16::MAX
                            } else {
                                0
                            })
                        }
                        ActionKind::Vector | ActionKind::Delta => {
                            let high = i16::MAX;
                            let low = if *kind == ActionKind::Delta {
                                i16::MIN
                            } else {
                                -high
                            };
                            let directions = [[high, 0], [low, 0], [0, high], [0, low], [0, 0]];
                            let i = usize::from(choice) % if opening { 4 } else { 5 };
                            ValueAtTick::Pair(if release { [0, 0] } else { directions[i] })
                        }
                        ActionKind::Button => unreachable!(),
                    };
                    case.axes.push((tick, slot, name.to_string(), value));
                }
            }
            if tick == 0 {
                case.held.clone_from(&row);
            } else if previous != row {
                case.changes.push((tick, row.clone()));
            }
            previous = row;
        }
    }

    fn attempt(&mut self, events: &[u8]) -> ResultOf<Option<Failure>> {
        let trial = Trial {
            stop: self.output.join("STOP"),
            failure: None,
            commands: Vec::new(),
            message: String::new(),
            corrected: false,
        };
        trial.check_cancel()?;
        self.generate(events);
        let scratch = TempDir::new_in(&self.output)?;
        let mut run = Run {
            exploration: Some(Box::new(trial)),
            ..Run::default()
        };
        let result = execute(
            &mut run,
            &self.tests,
            None,
            scratch.path(),
            None,
            &mut io::sink(),
        );
        let failure = run.exploration.as_mut().unwrap().failure.take();
        if failure.is_none()
            && let Err(error) = result
        {
            let message = &run.exploration.as_ref().unwrap().message;
            if !message.is_empty() {
                return Err(format!("{error}. {message}").into());
            }
            return Err(error.into());
        }
        run.verify()?;
        run.verify_inputs(&self.tests)?;
        let Some(key) = failure else {
            self.corrected += usize::from(run.exploration.as_ref().unwrap().corrected);
            scratch.close()?;
            return Ok(None);
        };
        let metadata = serde_json::to_vec_pretty(&json!({
            "seed":self.seed, "run":self.run, "events":events.len(), "failure":key
        }))?;
        let scenario = serde_json::to_vec_pretty(&self.tests.suite)?;
        Ok(Some(Failure {
            scratch,
            run,
            key,
            metadata,
            scenario,
        }))
    }
}

fn reduce<E>(
    events: &mut Vec<u8>,
    limit: u16,
    mut reproduces: impl FnMut(&[u8]) -> Result<bool, E>,
) -> Result<(u16, bool), E> {
    let n = events.len();
    if n == 0 {
        return Ok((0, true));
    }

    // Unique events make a subset mask identify one ordered candidate. Only
    // failed masks are stored, so no proposed sequence is ever retained.
    let mut failed = BTreeSet::new();
    let mut size = n;
    let mut start = 0usize;
    let mut calls = 0u16;

    loop {
        if events.is_empty() {
            return Ok((calls, true));
        }
        if start >= events.len() {
            if size == 1 {
                return Ok((calls, true));
            }
            size /= 2;
            start = 0;
            continue;
        }

        let end = (start + size).min(events.len());
        let mut candidate = events.clone();
        candidate.drain(start..end);
        let mask = candidate.iter().fold(0u64, |set, &i| set | (1u64 << i));
        if failed.contains(&mask) {
            // Repeating a failed candidate is skipped without a callback.
            start = end;
            continue;
        }
        if calls >= limit {
            return Ok((calls, false));
        }

        calls += 1;

        if reproduces(&candidate)? {
            *events = candidate;
            start = 0;
        } else {
            failed.insert(mask);
            start = end;
        }
    }
}

pub fn run(project: &Path, dir: &Path, options: &[OsString], out: &mut impl Write) -> ResultOf<()> {
    let (mut suite, mut selected, mut seed, mut runs, mut budget) = (None, None, None, None, None);
    let mut args = options.iter();
    while let Some(arg) = args.next() {
        let value = args.next().and_then(|s| s.to_str()).ok_or(USAGE)?;
        match arg.to_str() {
            Some("--suite") if suite.is_none() => suite = Some(value),
            Some("--scenario") if selected.is_none() => selected = Some(value),
            Some("--seed") if seed.is_none() => {
                seed = value.parse::<u64>().map(Some).map_err(|_| USAGE)?
            }
            Some("--runs") if runs.is_none() => {
                runs = value.parse::<u8>().map(Some).map_err(|_| USAGE)?
            }
            Some("--reduce") if budget.is_none() => {
                budget = value.parse::<u8>().map(Some).map_err(|_| USAGE)?
            }
            _ => return Err(USAGE.into()),
        }
    }
    let selected = selected.ok_or(USAGE)?;
    let seed = seed.ok_or(USAGE)?;
    let runs = runs.filter(|&n| n > 0).ok_or(USAGE)?;
    let budget = budget.unwrap_or(24);
    let mut tests = open(
        project,
        suite.unwrap_or(DEFAULT),
        Some(selected),
        false,
        None,
    )?;
    if tests.build.actions().unwrap().declarations().is_empty() {
        return Err("Declare at least one control in ax.toml".into());
    }
    tests.suite.scenarios.retain(|Object(c)| c.name == selected);
    let Object(case) = &mut tests.suite.scenarios[0];
    case.frames = None;
    case.audio = None;
    // The authored delay may not correct any of the generated samples.
    // Case::expand selects a real prediction miss when there is one.
    if let Some(Object(plan)) = &mut case.replay {
        plan.remote = None;
        plan.from = 0;
        plan.depth = 0;
        plan.stalls = 0;
    }
    let ticks = case.ticks;
    let stride = ticks.div_ceil(64).max(2);
    let mut events: Vec<_> = (0..ticks.div_ceil(stride) as u8).collect();
    launch::create(dir)?;
    let mut search = Search {
        tests,
        output: dir.canonicalize()?,
        seed,
        run: 1,
        stride,
        corrected: 0,
    };
    writeln!(
        out,
        "Exploring {selected} (seed {seed}, run limit {runs}, tick limit {ticks}). Create {}/STOP to cancel.",
        dir.display()
    )?;
    for number in 1..=runs {
        search.run = number;
        let Some(original) = search.attempt(&events)? else {
            continue;
        };
        let key = original.key.clone();
        let mut message = original.run.exploration.as_ref().unwrap().message.clone();
        if message.is_empty() {
            message = format!(
                "Confirmed comparison failed in {} ({})",
                key["pass"], key["difference"]
            );
        }
        original.save(&search.output, "original")?;
        writeln!(
            out,
            "Run {number} failed. See {}/original/run/rerun.txt and failure.json.\n{message}",
            dir.display()
        )?;
        let confirmed = match search.attempt(&events)? {
            Some(retry) => {
                retry.scratch.close()?;
                retry.key == key
            }
            None => false,
        };
        if !confirmed {
            return Err("Failure did not reproduce on confirmation. Original saved.".into());
        }
        let count = events.len();
        let mut best: Option<Failure> = None;
        let (calls, done) = reduce(
            &mut events,
            u16::from(budget),
            |candidate| -> ResultOf<bool> {
                let Some(f) = search.attempt(candidate)? else {
                    return Ok(false);
                };
                if f.key != key {
                    f.scratch.close()?;
                    return Ok(false);
                }
                if let Some(previous) = best.replace(f) {
                    previous.scratch.close()?;
                }
                Ok(true)
            },
        )?;
        if let Some(smaller) = best {
            smaller.save(&search.output, "reduced")?;
            writeln!(
                out,
                "Reduced case keeps {} of {count} input events. See {}/reduced/run/rerun.txt.",
                events.len(),
                dir.display()
            )?;
        }
        let status = if done {
            "complete"
        } else if budget == 0 {
            "disabled"
        } else {
            "budget exhausted"
        };
        return Err(format!(
            "Failure reproduced. Reduction {status}. Used {calls}/{budget} trials."
        )
        .into());
    }
    writeln!(
        out,
        "Passed all generated runs ({runs}/{runs}). Verified rollback in {}.",
        search.corrected
    )?;
    Ok(())
}
