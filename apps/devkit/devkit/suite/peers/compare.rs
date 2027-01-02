//! Receipt validation, peer agreement and confirmed-tick fingerprint comparisons.
use super::super::report_line;
use super::relay::LinkSettings;
use super::{Expected, PeerRun, StraightRun, safe_text};
use crate::launch;
use ax_core::{MAX_PREDICTION, Sample, cartridge};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fingerprint {
    pub(super) rect: [u8; 32],
    pub(super) hud: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TraceDiff {
    pub(super) tick: usize,
    pub(super) field: &'static str,
}

pub(super) fn parse_fingerprints(
    bytes: &[u8],
    max_rows: usize,
) -> Result<Vec<Fingerprint>, String> {
    if bytes.len() < launch::PEER_TRACE_MAGIC.len()
        || &bytes[..launch::PEER_TRACE_MAGIC.len()] != launch::PEER_TRACE_MAGIC
    {
        return Err("missing or invalid trace sidecar header".into());
    }
    let body = &bytes[launch::PEER_TRACE_MAGIC.len()..];
    if !body.len().is_multiple_of(launch::PEER_TRACE_ROW) {
        return Err("trace sidecar has a partial row".into());
    }
    let rows = body.len() / launch::PEER_TRACE_ROW;
    if rows > max_rows {
        return Err("trace sidecar exceeds the scenario tick limit".into());
    }
    let mut result = Vec::with_capacity(rows);
    for row in body.chunks_exact(launch::PEER_TRACE_ROW) {
        result.push(Fingerprint {
            rect: row[..32].try_into().unwrap(),
            hud: row[32..].try_into().unwrap(),
        });
    }
    Ok(result)
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn first_trace_difference(
    a: &[Fingerprint],
    b: &[Fingerprint],
    common: usize,
) -> Option<TraceDiff> {
    for tick in 0..common.min(a.len()).min(b.len()) {
        if a[tick].rect != b[tick].rect {
            return Some(TraceDiff {
                tick,
                field: "rects",
            });
        }
        if a[tick].hud != b[tick].hud {
            return Some(TraceDiff { tick, field: "hud" });
        }
    }
    None
}

pub(super) fn compare_fingerprints(
    a_name: &str,
    a: &[Fingerprint],
    b_name: &str,
    b: &[Fingerprint],
    common: usize,
) -> Result<(), String> {
    match first_trace_difference(a, b, common) {
        Some(diff) => Err(format!(
            "{a_name} and {b_name} differ at confirmed tick {} ({})",
            diff.tick, diff.field
        )),
        None => Ok(()),
    }
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn hex64(value: &Value) -> bool {
    value.as_str().is_some_and(is_hex64)
}

fn require(ok: bool, message: impl Into<String>) -> Result<(), String> {
    if ok { Ok(()) } else { Err(message.into()) }
}

fn num(value: &Value, expected: u64) -> bool {
    value.as_u64() == Some(expected)
}

fn check_result(report: &Value, expected: &Expected) -> Result<(), String> {
    let result = report.get("result").ok_or("receipt lacks result")?;
    if let Some(exact) = &expected.exact {
        require(result == exact, format!("result differs: got {result}"))?;
    } else if expected.unfinished {
        require(
            result.is_null(),
            "match finished without an exact expectation",
        )?;
    }
    Ok(())
}

fn check_straight_identity(run: &StraightRun, expected: &Expected) -> Result<(), String> {
    let report = &run.report;
    let identity = &report["identity"];
    require(report["version"] == 1, "straight version")?;
    require(report["partial"] == false, "straight partial")?;
    require(report["phase"] == "complete", "straight phase")?;
    require(report["initialized"] == true, "straight initialized")?;
    require(
        num(&report["requested"], expected.ticks.into()),
        "straight requested",
    )?;
    require(
        num(&report["forward"], expected.ticks.into()),
        "straight forward",
    )?;
    require(
        report["last_confirmed"].as_i64() == Some(i64::from(expected.ticks) - 1),
        "straight last_confirmed",
    )?;
    require(identity["runtime"] == launch::RUNTIME, "straight runtime")?;
    require(
        num(&identity["hz"], ax_core::scheduler::TICK_HZ.into()),
        "straight hz",
    )?;
    require(identity["paced"] == false, "straight paced")?;
    require(
        num(&identity["prediction_window"], launch::WINDOW as u64),
        "straight prediction_window",
    )?;
    require(
        num(&identity["input_delay"], launch::INPUT_DELAY as u64),
        "straight input_delay",
    )?;
    require(identity["neutral"] == false, "straight neutral")?;
    require(identity["roster"] == "local", "straight roster")?;
    require(
        identity["required"] == json!(["cpu_game"]),
        "straight required",
    )?;
    require(
        identity["effective"] == identity["required"],
        "straight effective",
    )?;
    require(
        identity["session_file_sha256"] == expected.session,
        "straight session hash",
    )?;
    require(
        identity["schema_file_sha256"] == expected.schema,
        "straight schema hash",
    )?;
    require(identity["rom_sha256"] == expected.rom, "straight ROM hash")?;
    require(
        identity["player_sha256"] == expected.console,
        "straight Console hash",
    )?;
    require(
        identity["inputs_sha256"] == expected.canonical,
        "straight input hash",
    )?;
    require(
        num(&identity["seed"], expected.seed.into()),
        "straight seed",
    )?;
    require(
        num(&identity["slots"], expected.owners.len() as u64),
        "straight slots",
    )?;
    require(hex64(&identity["context_sha256"]), "straight context hash")?;
    require(hex64(&identity["rules_sha256"]), "straight rules hash")?;
    require(hex64(&identity["actions_sha256"]), "straight actions hash")?;
    require(
        identity["format"]["sample_bytes"] == Sample::BYTE_LEN,
        "straight sample bytes",
    )?;
    require(
        num(&identity["format"]["manifest"], expected.manifest.into()),
        "straight manifest",
    )?;
    require(
        num(
            &identity["format"]["contract"],
            cartridge::MATCH_CONTRACT_VERSION.into(),
        ),
        "straight contract",
    )?;
    match &expected.expect_hash {
        Some(digest) => require(
            identity["expect_sha256"].as_str() == Some(digest.as_str()),
            "straight expect hash",
        )?,
        None => require(
            identity.get("expect_sha256").is_none(),
            "straight unexpected expect hash",
        )?,
    }
    match (&run.plan, &run.recording) {
        (Some(plan), Some(_)) => {
            require(
                identity["schedule_sha256"].as_str() == Some(plan.sha256.as_str()),
                "straight schedule hash",
            )?;
        }
        (None, None) => {
            require(
                identity.get("schedule_sha256").is_none(),
                "straight unexpected schedule hash",
            )?;
            require(
                report
                    .get("artifacts")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty),
                "straight artifacts",
            )?;
        }
        (Some(_), None) => return Err("straight recording artifact".into()),
        (None, Some(_)) => return Err("straight unexpected recording".into()),
    }
    Ok(())
}

fn straight_evidence_suffix(run: &StraightRun) -> String {
    let mut suffix = String::from("; see straight/report.json");
    if let Some(plan) = &run.plan {
        suffix.push_str(&format!(", plan {}", plan.name));
    }
    if let Some(recording) = &run.recording {
        suffix.push_str(&format!(
            ", straight recording {} (reproduce inside the output folder with ax-console run game.axrom --replay {} --out reproduce-straight)",
            recording.name, recording.name
        ));
    }
    suffix
}

fn safe_diff(value: &Value) -> Option<String> {
    let text = value.to_string();
    report_line(&text).then_some(text)
}

fn straight_mismatch_message(run: &StraightRun) -> String {
    let report = &run.report;
    let diff = &report["first_difference"];
    let tick = diff["tick"]
        .as_i64()
        .or_else(|| report["failed_tick"].as_i64())
        .unwrap_or(-1);
    let reason = safe_text(report["reason"].as_str());
    let field = safe_text(report["field"].as_str());
    let mut message = format!("straight check failed at tick {tick}: {reason} ({field})");
    if let Some(watch) = diff["watch"].as_str().filter(|s| report_line(s)) {
        message.push_str(&format!(", watch {watch}"));
        if let Some(property) = diff["property"].as_i64() {
            message.push_str(&format!(", property {property}"));
        }
    }
    if let Some(expected) = diff.get("expected").and_then(safe_diff) {
        message.push_str(&format!(", expected {expected}"));
    }
    if let Some(actual) = diff.get("actual").and_then(safe_diff) {
        message.push_str(&format!(", actual {actual}"));
    }
    message.push_str(&straight_evidence_suffix(run));
    message
}

fn straight_failure_message(run: &StraightRun) -> String {
    let report = &run.report;
    let status = run.status.code().unwrap_or(-1);
    let phase = safe_text(report["phase"].as_str());
    let reason = safe_text(report["reason"].as_str());
    let field = safe_text(report["field"].as_str());
    let mut message = format!(
        "straight Console failed with status {status} in phase {phase}: {reason} ({field})"
    );
    if let Some(tick) = report["failed_tick"].as_i64() {
        message.push_str(&format!(" at tick {tick}"));
    }
    if let Some(detail) = report["detail"]
        .as_str()
        .filter(|s| s.len() <= 512 && report_line(s))
    {
        message.push_str(&format!(": {detail}"));
    }
    message.push_str(&straight_evidence_suffix(run));
    message
}

pub(super) fn validate_straight(run: &StraightRun, expected: &Expected) -> Result<(), String> {
    let report = &run.report;
    let code = run.status.code().unwrap_or(-1);
    if code == 1 && report["status"] == "mismatch" {
        check_straight_identity(run, expected)?;
        require(report["exit"] == 1, "straight mismatch exit")?;
        require(
            report["reason"].as_str().is_some_and(report_line),
            "straight mismatch reason",
        )?;
        require(
            report["field"].as_str().is_some_and(report_line),
            "straight mismatch field",
        )?;
        require(
            report["first_difference"].is_object(),
            "straight mismatch first_difference",
        )?;
        require(
            report["first_difference"]["tick"].is_i64() || report["failed_tick"].is_i64(),
            "straight mismatch tick",
        )?;
        require(report.get("result").is_some(), "straight mismatch result")?;
        return Err(straight_mismatch_message(run));
    }
    if !(code == 0 && run.status.success()) {
        return Err(straight_failure_message(run));
    }
    check_straight_identity(run, expected)?;
    require(report["status"] == "ok", "straight status")?;
    require(report["exit"] == 0, "straight exit")?;
    require(report["reason"].is_null(), "straight reason")?;
    require(report["field"].is_null(), "straight field")?;
    require(report["failed_tick"].is_null(), "straight failed_tick")?;
    require(
        report["first_difference"].is_null(),
        "straight first_difference",
    )?;
    require(
        report["confirmed_inputs_sha256"] == expected.canonical,
        "straight confirmed inputs",
    )?;
    check_result(report, expected)?;
    Ok(())
}

fn check_peer_identity(
    report: &Value,
    expected: &Expected,
    owner: usize,
    paced: bool,
) -> Result<(), String> {
    let identity = &report["identity"];
    let peer = &report["peer"];
    require(peer.is_object(), "missing peer receipt")?;
    require(peer["agreed"] == true, "peer not agreed")?;
    require(
        peer["slot"] == json!(expected.slots[owner][0]),
        "peer ticket slot",
    )?;
    require(identity["rom_sha256"] == expected.rom, "peer ROM hash")?;
    require(
        identity["player_sha256"] == expected.console,
        "peer Console hash",
    )?;
    require(
        identity["context_sha256"] == expected.context,
        "peer context hash",
    )?;
    require(
        num(&identity["hz"], ax_core::scheduler::TICK_HZ.into()),
        "peer hz",
    )?;
    require(
        num(&identity["prediction_window"], MAX_PREDICTION as u64),
        "peer prediction window",
    )?;
    require(identity["late"].is_null(), "peer late")?;
    require(identity["paced"] == paced, "peer paced")?;
    require(identity["presentation"] == "rects", "peer presentation")?;
    require(identity["owners"] == expected.owners_json, "peer owners")?;
    require(
        identity["local_slots"] == json!(expected.slots[owner]),
        "peer local slots",
    )?;
    require(identity["local_peer"] == owner, "peer local owner")?;
    require(
        identity["inputs_sha256"] == expected.owner_hashes[owner],
        "peer local input hash",
    )?;
    let limits = &report["limits"];
    require(
        num(&limits["ticks"], launch::SCRIPT_TICKS.into()),
        "peer limits ticks",
    )?;
    require(
        limits["wait_timeout_seconds"] == launch::PEER_WAIT.as_secs(),
        "peer wait timeout",
    )?;
    require(
        limits["sync_timeout_seconds"] == launch::PEER_SYNC.as_secs(),
        "peer sync timeout",
    )?;
    require(
        limits["timeout_seconds"] == launch::timed_run_timeout(expected.ticks).as_secs(),
        "peer overall timeout",
    )?;
    if paced {
        require(
            limits.get("stall_retries").is_none(),
            "peer paced stall retries",
        )?;
    } else {
        require(num(&limits["stall_retries"], 0), "peer stall retries")?;
    }
    Ok(())
}

pub(super) fn validate_peer(
    peer_run: &PeerRun,
    expected: &Expected,
    paced: bool,
    partial: bool,
) -> Result<(), String> {
    let report = &peer_run.report;
    let peer = &report["peer"];
    let code = peer_run.status.code().unwrap_or(-1);
    require(
        report["version"] == 1,
        format!("{}: version", peer_run.name),
    )?;
    require(
        report["partial"] == json!(partial),
        format!("{}: partial", peer_run.name),
    )?;
    require(
        report["initialized"] == true,
        format!("{}: initialized", peer_run.name),
    )?;
    require(
        num(&report["requested"], expected.ticks.into()),
        format!("{}: requested", peer_run.name),
    )?;
    require(
        report["exit"].as_i64() == Some(i64::from(code)),
        format!("{}: exit code", peer_run.name),
    )?;
    check_peer_identity(report, expected, peer_run.owner, paced)
        .map_err(|e| format!("{}: {e}", peer_run.name))?;
    let confirmed = peer["confirmed"]
        .as_array()
        .ok_or_else(|| format!("{}: missing confirmed rows", peer_run.name))?;
    if partial {
        require(
            code != 0 && !peer_run.status.success(),
            format!("{}: interrupted console must exit nonzero", peer_run.name),
        )?;
        require(
            !matches!(report["status"].as_str(), Some("ok" | "mismatch")),
            format!("{}: interrupted status", peer_run.name),
        )?;
        require(
            report["result"].is_null(),
            format!("{}: partial result", peer_run.name),
        )?;
        require(
            report["reason"].is_string(),
            format!("{}: missing reason", peer_run.name),
        )?;
        require(
            report["phase"].is_string(),
            format!("{}: missing phase", peer_run.name),
        )?;
        require(
            report
                .get("artifacts")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty),
            format!("{}: artifacts", peer_run.name),
        )?;
        let expected_rows = match report["last_confirmed"].as_i64() {
            None => 0,
            Some(last) if last >= 0 => usize::try_from(last).unwrap() + 1,
            Some(_) => return Err(format!("{}: negative last_confirmed", peer_run.name)),
        };
        let rows = peer_run.sidecar.rows.len();
        require(
            rows == expected_rows,
            format!(
                "{}: sidecar has {rows} rows for last_confirmed {}",
                peer_run.name, report["last_confirmed"]
            ),
        )?;
        if !peer["confirmed_inputs_sha256"].is_null() {
            require(
                peer["confirmed_inputs_sha256"].as_str() == Some(expected.canonical.as_str()),
                format!("{}: partial confirmed input digest", peer_run.name),
            )?;
            require(
                rows == usize::from(expected.ticks),
                format!(
                    "{}: full confirmation digest without all rows",
                    peer_run.name
                ),
            )?;
        }
        if !peer["trace_sha256"].is_null() {
            let trace_hex = peer["trace_sha256"]
                .as_str()
                .filter(|s| is_hex64(s))
                .ok_or_else(|| format!("{}: partial trace hash", peer_run.name))?;
            let last = peer_run
                .sidecar
                .rows
                .last()
                .ok_or_else(|| format!("{}: trace hash without rows", peer_run.name))?;
            require(
                trace_hex == encode_hex(&last.rect),
                format!("{}: partial sidecar rect digest", peer_run.name),
            )?;
        }
        require(
            peer["hud_trace"].is_null(),
            format!("{}: partial HUD trace", peer_run.name),
        )?;
        require(
            confirmed.len() == rows.min(8),
            format!("{}: confirmed row prefix length", peer_run.name),
        )?;
    } else {
        require(
            code == 0 && peer_run.status.success(),
            format!("{}: peer console exited nonzero", peer_run.name),
        )?;
        require(
            report["status"] == "ok",
            format!("{}: status", peer_run.name),
        )?;
        require(
            report["phase"] == "complete",
            format!("{}: phase", peer_run.name),
        )?;
        require(
            report["reason"].is_null(),
            format!("{}: reason", peer_run.name),
        )?;
        require(
            report["field"].is_null(),
            format!("{}: field", peer_run.name),
        )?;
        require(
            report["failed_tick"].is_null(),
            format!("{}: failed_tick", peer_run.name),
        )?;
        require(
            report["first_difference"].is_null(),
            format!("{}: first_difference", peer_run.name),
        )?;
        require(
            report
                .get("artifacts")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty),
            format!("{}: artifacts", peer_run.name),
        )?;
        require(
            num(&report["forward"], expected.ticks.into()),
            format!("{}: forward", peer_run.name),
        )?;
        require(
            report["last_confirmed"].as_i64() == Some(i64::from(expected.ticks) - 1),
            format!("{}: last_confirmed", peer_run.name),
        )?;
        require(
            peer["confirmed_inputs_sha256"] == expected.canonical,
            format!("{}: confirmed inputs digest", peer_run.name),
        )?;
        require(
            peer["trace_sha256"].as_str().is_some_and(is_hex64),
            format!("{}: trace hash", peer_run.name),
        )?;
        require(
            peer["hud_trace"]["rows"].as_u64() == Some(u64::from(expected.ticks)),
            format!("{}: HUD rows", peer_run.name),
        )?;
        require(
            peer["hud_trace"]["quads"].as_u64().is_some(),
            format!("{}: HUD quads", peer_run.name),
        )?;
        require(
            peer["hud_trace"]["sha256"].as_str().is_some_and(is_hex64),
            format!("{}: HUD hash", peer_run.name),
        )?;
        require(
            confirmed.len() == usize::from(expected.ticks).min(8),
            format!("{}: confirmed prefix length", peer_run.name),
        )?;
        let rows = peer_run.sidecar.rows.len();
        require(
            rows == usize::from(expected.ticks),
            format!(
                "{}: trace sidecar rows {rows}, expected {}",
                peer_run.name, expected.ticks
            ),
        )?;
        let last = peer_run
            .sidecar
            .rows
            .last()
            .ok_or_else(|| format!("{}: empty trace sidecar", peer_run.name))?;
        let rect_hex = encode_hex(&last.rect);
        let hud_hex = encode_hex(&last.hud);
        require(
            peer["trace_sha256"].as_str() == Some(rect_hex.as_str()),
            format!(
                "{}: sidecar rect digest differs from receipt",
                peer_run.name
            ),
        )?;
        require(
            peer["hud_trace"]["sha256"].as_str() == Some(hud_hex.as_str()),
            format!("{}: sidecar HUD digest differs from receipt", peer_run.name),
        )?;
        check_result(report, expected).map_err(|e| format!("{}: {e}", peer_run.name))?;
    }
    Ok(())
}

pub(super) fn compare_stage_peers(peers: &[PeerRun], partial: bool) -> Result<Value, String> {
    let common = peers
        .iter()
        .map(|p| p.sidecar.rows.len())
        .min()
        .unwrap_or(0);
    for other in peers.iter().skip(1) {
        compare_fingerprints(
            &peers[0].name,
            &peers[0].sidecar.rows,
            &other.name,
            &other.sidecar.rows,
            common,
        )?;
        compare_confirmed_prefix(&peers[0], other, common)?;
    }
    if !partial {
        let trace = peers[0].report["peer"]["trace_sha256"]
            .as_str()
            .unwrap_or("");
        let hud = peers[0].report["peer"]["hud_trace"]["sha256"]
            .as_str()
            .unwrap_or("");
        for other in peers.iter().skip(1) {
            require(
                other.report["peer"]["trace_sha256"].as_str() == Some(trace),
                format!(
                    "{}: rectangle trace differs from {}",
                    other.name, peers[0].name
                ),
            )?;
            require(
                other.report["peer"]["hud_trace"]["sha256"].as_str() == Some(hud),
                format!("{}: HUD trace differs from {}", other.name, peers[0].name),
            )?;
        }
    }
    Ok(json!({"common_ticks": common, "first_difference": null}))
}

pub(super) fn compare_straight_peers(
    straight: &StraightRun,
    peers: &[PeerRun],
    expected: &Expected,
) -> Result<Value, String> {
    let result = &straight.report["result"];
    require(
        straight.report["confirmed_inputs_sha256"] == expected.canonical,
        "straight confirmed inputs digest",
    )?;
    for peer in peers {
        require(
            peer.report["result"] == *result,
            format!("{}: result differs from straight Console", peer.name),
        )?;
        require(
            peer.report["peer"]["confirmed_inputs_sha256"] == expected.canonical,
            format!("{}: confirmed inputs differ from straight run", peer.name),
        )?;
    }
    Ok(json!({
        "canonical_inputs_sha256": "match",
        "result": "match",
    }))
}

pub(super) fn compare_cross(clean: &[PeerRun], impaired: &[PeerRun]) -> Result<Value, String> {
    let clean_first = &clean[0];
    let mut common_all = clean_first.sidecar.rows.len();
    for other in impaired {
        let common = clean_first.sidecar.rows.len().min(other.sidecar.rows.len());
        common_all = common_all.min(other.sidecar.rows.len());
        compare_fingerprints(
            &clean_first.name,
            &clean_first.sidecar.rows,
            &other.name,
            &other.sidecar.rows,
            common,
        )
        .map_err(|e| format!("clean/impaired: {e}"))?;
        compare_confirmed_prefix(clean_first, other, common)?;
    }
    Ok(json!({"common_ticks": common_all, "first_difference": null}))
}

fn compare_confirmed_prefix(a: &PeerRun, b: &PeerRun, common: usize) -> Result<(), String> {
    let a_rows = confirmed_rows(a);
    let b_rows = confirmed_rows(b);
    for tick in 0..common.min(8) {
        if a_rows.get(tick) != b_rows.get(tick) {
            return Err(format!(
                "{} and {} differ in confirmed row {tick}",
                a.name, b.name
            ));
        }
    }
    Ok(())
}

fn confirmed_rows(peer: &PeerRun) -> &[Value] {
    peer.report["peer"]["confirmed"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub(super) fn peer_length_is_final_loss(
    report: &Value,
    owner: usize,
    ticks: u16,
    final_loss: bool,
) -> bool {
    report["reason"] == "peer_length"
        && report["status"] == "invalid_input"
        && final_loss
        && owner == 1
        && report["phase"] == "play"
        && report["field"] == "peer"
        && report["failed_tick"].as_i64() == Some(i64::from(ticks) - 1)
}

pub(super) fn validate_interrupted(
    peers: &[PeerRun],
    link: LinkSettings,
    relay: &Value,
    ticks: u16,
) -> Result<(), String> {
    let fault = &relay["fault"];
    let requested = if link.loss_at.is_some() {
        "loss"
    } else {
        "disconnect"
    };
    let tick = link.loss_at.or(link.disconnect_at).unwrap();
    require(fault["applied"] == true, "injected fault was not observed")?;
    require(fault["reason"].as_str() == Some(requested), "fault reason")?;
    require(fault["stage"] == "input", "fault stage")?;
    require(num(&fault["tick"], tick.into()), "fault tick")?;
    let directions = fault["directions"]
        .as_array()
        .ok_or("missing fault directions")?;
    require(!directions.is_empty(), "fault affected no direction")?;
    if link.loss_at.is_some() {
        require(
            fault["dropped"].as_u64() == Some(1),
            "loss must suppress exactly one input",
        )?;
        require(
            fault["directions"] == json!([[0, 1]]),
            "loss did not affect only 0->1",
        )?;
    } else {
        require(
            directions.contains(&json!([0, 1])) && directions.contains(&json!([1, 0])),
            "disconnect did not affect both link directions",
        )?;
    }
    let final_loss = link.loss_at == Some(ticks.saturating_sub(1)) && link.disconnect_at.is_none();
    let mut failed_tick = false;
    let min_rows = peers
        .iter()
        .map(|peer| peer.sidecar.rows.len())
        .min()
        .unwrap_or(0);
    require(
        min_rows <= usize::from(tick),
        format!("interrupted peers confirmed beyond the injected tick {tick}"),
    )?;
    for peer in peers {
        let report = &peer.report;
        let code = peer.status.code().unwrap_or(0);
        require(
            code != 0 && !peer.status.success(),
            format!("{}: injected fault did not interrupt", peer.name),
        )?;
        require(
            report["exit"].as_i64() == Some(i64::from(code)),
            format!("{}: interrupted exit", peer.name),
        )?;
        require(
            report["result"].is_null(),
            format!("{}: interrupted result", peer.name),
        )?;
        require(
            report["partial"] == true,
            format!("{}: interrupted partial", peer.name),
        )?;
        require(
            report["status"] != "ok",
            format!("{}: interrupted status", peer.name),
        )?;
        let reason = report["reason"].as_str().unwrap_or("");
        let phase = report["phase"].as_str().unwrap_or("");
        require(
            matches!(phase, "play" | "complete"),
            format!("{}: unexpected interruption stage {phase}", peer.name),
        )?;
        require(
            report["field"] == "peer",
            format!("{}: interruption field {}", peer.name, report["field"]),
        )?;
        let ordinary = matches!(
            reason,
            "peer_timeout" | "peer_io" | "peer_packet" | "peer_stall" | "peer_disconnect"
        );
        let final_length = peer_length_is_final_loss(report, peer.owner, ticks, final_loss);
        require(
            ordinary || final_length,
            format!("{}: unexpected interruption reason {reason}", peer.name),
        )?;
        if let Some(at) = report["failed_tick"].as_i64() {
            require(
                at >= i64::from(tick),
                format!(
                    "{}: failure at tick {at} precedes injected tick {tick}",
                    peer.name
                ),
            )?;
            failed_tick = true;
        }
    }
    require(
        failed_tick,
        "interrupted consoles did not report a failed tick",
    )?;
    Ok(())
}
