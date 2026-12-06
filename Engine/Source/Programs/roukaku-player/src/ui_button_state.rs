use super::*;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "ios"
))]
pub(super) fn log_consumed_vn_step(
    player_sequence: u64,
    kind: &str,
    source: &roukaku_player_vn::NativeVnHostCommandSource,
) -> Result<(), roukaku_platform::PlatformError> {
    let evidence = source.last_step_evidence().ok_or_else(|| {
        roukaku_platform::PlatformError::new(
            roukaku_platform::PlatformErrorCode::InvalidState,
            "player.runtime.evidence",
            "ROUKAKU_PLAYER_VN_EVIDENCE_MISSING: consumed input has no runtime evidence",
        )
    })?;
    let join_or_dash = |items: Vec<String>| {
        if items.is_empty() {
            "-".to_string()
        } else {
            items.join(",")
        }
    };
    let coverage = join_or_dash(evidence.coverage_reached.iter().cloned().collect());
    let current_state_id = evidence.current_state_id.as_deref().unwrap_or("-");
    let pending_choice_ids = join_or_dash(evidence.pending_choice_ids.clone());
    let terminal_route_ids = join_or_dash(evidence.terminal_route_ids.iter().cloned().collect());
    tracing::trace!(
        event = "roukaku.player.input.consumed",
        session_id = source.session_id(),
        player_sequence,
        kind,
        "Player host consumed platform input"
    );
    tracing::trace!(
        event = "roukaku.player.vn.step",
        session_id = source.session_id(),
        player_sequence,
        fixed_step = evidence.fixed_step,
        coverage = %coverage,
        presentation_count = evidence.presentation_count,
        coverage_count = evidence.coverage_reached.len(),
        current_state_id,
        pending_choice_ids = %pending_choice_ids,
        terminal_route_ids = %terminal_route_ids,
        "Player host committed RuntimeWorld VN step"
    );
    Ok(())
}

#[cfg(not(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "ios"
)))]
pub(super) fn run_bundled_game(
    _test_null_audio: bool,
    _preview_control: bool,
) -> Result<(), PlayerCliError> {
    Err("native RoukakuPlayer bundle host is unavailable on this platform".into())
}

pub(super) fn parse_usize_arg(
    args: &mut impl Iterator<Item = std::ffi::OsString>,
    option: &str,
) -> Result<usize, PlayerCliError> {
    let raw = args
        .next()
        .ok_or_else(|| format!("missing {option} value"))?;
    let value = raw
        .to_string_lossy()
        .parse::<usize>()
        .map_err(|_| format!("invalid {option} value"))?;
    if value == 0 {
        return Err(format!("{option} must be non-zero").into());
    }
    Ok(value)
}

pub(super) fn write_json<T: serde::Serialize>(
    path: PathBuf,
    value: &T,
) -> Result<(), PlayerCliError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}
