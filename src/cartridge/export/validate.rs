//! Independent checks for a saved project. No initialization or publication.
use super::{
    ActionSchema, AnalysisFile, BTreeMap, BTreeSet, Budgets, Context, Diagnostic, Path,
    SourceLimits, document::Work, encode_manifest, limited_input, modules, pack_atlases, skies,
    streams, trackers,
};

/// A bad document blocks checks that depend on its declarations, but not the
/// compiler. A bad asset does not prevent checking the other sources.
pub struct ProjectCheck {
    pub game: Result<Vec<AnalysisFile>, String>,
    pub project: Result<DeclarationsCheck, Diagnostic>,
}

pub struct DeclarationsCheck {
    pub actions: Option<ActionSchema>,
    pub session: Context,
    pub issues: Vec<Diagnostic>,
    pub warnings: Vec<String>,
    manifest: Vec<u8>,
    schema: u16,
    input_bytes: usize,
}

impl DeclarationsCheck {
    /// Check another saved roster against the same declarations, even if an asset failed.
    pub fn check_session(&self, session: &Context) -> Result<(), Diagnostic> {
        super::super::reader::check_manifest(
            &self.manifest,
            self.schema,
            Some(session),
            &Budgets::new(self.input_bytes),
        )
        .map(|_| ())
        .map_err(|error| Diagnostic::new("session", error.to_string()))
    }
}

pub fn validate(project: &Path, session: Option<Context>, analyze: bool) -> ProjectCheck {
    let limits = SourceLimits::from(usize::MAX).bounded();
    let mut files = Vec::new();
    let game =
        modules::link(project, limits.code_bytes, analyze.then_some(&mut files)).map(|_| files);
    let project = declarations(project, limits, session);
    ProjectCheck { game, project }
}

fn declarations(
    root: &Path,
    limits: SourceLimits,
    session: Option<Context>,
) -> Result<DeclarationsCheck, Diagnostic> {
    let config = limited_input(root, "ax.toml", limits.input_bytes)?;
    let mut data = encode_manifest(&config)?;
    let mut issues = Vec::new();
    if let Err(reason) = data.materials.verified(root, &config, limits)
        && let Some(issue) = data.materials.load_issue(&reason)
    {
        issues.push(issue);
    }
    if let Err(issue) = data.materials.baked(root, &config, limits) {
        issues.push(issue);
    }
    let mut targets = data.materials.targets;
    let mut check = DeclarationsCheck {
        actions: data.actions,
        session: session.unwrap_or(data.preview),
        issues,
        warnings: Vec::new(),
        manifest: data.manifest,
        schema: data.schema,
        input_bytes: limits.input_bytes,
    };
    if let Err(issue) = check.check_session(&check.session) {
        check.issues.push(issue);
    }
    let issues = &mut check.issues;

    // Group ranges that share a file, as export does. Diagnose a missing
    // recording once, even if the game declares a whole bank of clips.
    let mut recordings: BTreeMap<_, streams::Inputs> = BTreeMap::new();
    for (id, input) in data.streams {
        recordings
            .entry(input.name.clone())
            .or_default()
            .insert(id, input);
    }
    for bank in recordings.values() {
        if let Err(issue) = streams::process(
            root,
            bank,
            limits,
            Some((&mut Vec::new(), &mut Vec::new())),
            Work::default(),
        ) {
            issues.push(issue);
        }
    }
    let mut seen = BTreeSet::new();
    for (id, name) in &data.trackers {
        if seen.insert(name)
            && let Err(issue) =
                trackers::load(root, id, name, limits.media_bytes(), Work::default())
        {
            issues.push(issue);
        }
    }
    let surface = match super::pack_shaders(
        root,
        &check.manifest,
        &data.shaders,
        &data.atlases,
        limits.input_bytes,
    ) {
        Ok((_, surface)) => surface,
        Err(issue) => {
            issues.push(issue);
            false
        }
    };
    let limit = limits.artwork_bytes;
    for sky in data.skies {
        if let Err(issue) = skies::pack(root, &BTreeMap::from([sky]), limit, None) {
            issues.push(issue);
        }
    }
    for atlas in data.atlases {
        if let Err(issue) = pack_atlases(root, &[atlas], limit, None) {
            issues.push(issue);
        }
    }
    for mesh in data.mesh {
        let slots = if let Some(usage) = targets.remove(&mesh.id) {
            if let Some(issue) = usage.unavailable {
                issues.push(mesh.unavailable(
                    root,
                    limit,
                    super::MeshTargets {
                        slots: &usage.slots,
                        surface,
                    },
                    issue,
                ));
                continue;
            }
            usage.slots
        } else {
            Default::default()
        };
        match mesh.prepare(
            root,
            limit,
            super::MeshTargets {
                slots: &slots,
                surface,
            },
        ) {
            Ok(prepared) => check.warnings.extend(prepared.warning),
            Err(mut issue) => {
                issue.record.get_or_insert(mesh.id);
                issues.push(issue);
            }
        }
    }
    Ok(check)
}
