//! Render production section models with the isolated no-network flow vault.
use super::*;
pub(crate) fn layout(root: PathBuf) -> Result<()> {
    let local_root = root.join("local-discovery");
    let live_root = root.join("local-controls");
    let paths = seed(root, Profile::Mac)?;
    // Two distinct real log inputs distinguish the 7-day chart from the
    // project and session lists even when run away from the reference date.
    let prior = Timestamp::from_second(Timestamp::now().as_second() - 10 * 86400)?.to_string();
    let header = json!({"type":"session_meta","timestamp":prior,"payload":{"id":"synthetic-pegasus","cwd":"/synthetic/Pegasus","model":"gpt-5.5"}});
    let u = json!({"input_tokens":800,"cached_input_tokens":300,"output_tokens":100});
    let row = json!({"type":"event_msg","timestamp":prior,"payload":{"type":"token_count","info":{"last_token_usage":u,"total_token_usage":u}}});
    fs::write(
        paths.codex.join("sessions/prior.jsonl"),
        format!("{header}\n{row}\n"),
    )?;
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths, wake, Some(Arc::new(Empty)), reading)?;
    app.effect = None;
    app.prefs.cadence = Cadence::Manual;
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root)?;
    app.start();
    let initial = app.render();
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into()))?;
        settle(&mut app)?;
    }
    app.dispatch(Action::Command("source/codex".into()))?;
    settle(&mut app)?;
    let mut frames = Vec::new();
    for ko in [false, true] {
        app.prefs.ko = ko;
        app.prefs.save(&app.paths.root)?;
        for section in Section::ALL {
            app.dispatch(Action::OpenSection(section))?;
            settle(&mut app)?;
            frames.push(app.render());
        }
    }
    let mut extras = vec![("start", initial)];
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root)?;
    for (label, action) in [
        ("codex", Action::SelectProvider("codex".into())),
        ("claude", Action::SelectProvider("claude".into())),
        ("controls", Action::OpenSection(Section::Notch)),
        ("return", Action::OpenSection(Section::Usage)),
        ("analytics", Action::Command("usage/analytics".into())),
        ("overview", Action::Command("usage/overview".into())),
        ("today", Action::Command("usage/open/today".into())),
        ("back", Action::Command("usage/back".into())),
        ("seven", Action::Command("usage/open/usage".into())),
        ("return", Action::Command("usage/back".into())),
        ("projects", Action::Command("usage/open/projects".into())),
        ("return", Action::Command("usage/back".into())),
        ("sessions", Action::Command("usage/open/sessions".into())),
        ("return", Action::Command("usage/back".into())),
        ("limits", Action::Command("usage/limits".into())),
    ] {
        let frame = transition(&mut app, action)?;
        if label != "return" {
            extras.push((label, frame));
        }
    }
    partial_layouts(&mut app, &mut extras)?;
    if !app.stop() {
        return Err("Layout worker shutdown failed".into());
    }
    local_layouts(local_root, &mut extras)?;
    local_controls(live_root, &frames, &extras)
}

// Today's synthetic log has a verified total plus one oversized line.
// Yesterday has only an unresolved counter. Selection must change the hint.
fn partial_layouts(app: &mut App, extras: &mut Vec<(&'static str, DesktopState)>) -> Result<()> {
    let yesterday = app
        .zone
        .to_datetime(Timestamp::now())
        .date()
        .yesterday()?
        .to_zoned(app.zone.clone())?
        .timestamp();
    {
        let mut store = coderim_storage::Store::open(&app.paths.db(Source::Codex), Source::Codex)?;
        let mut write = store.begin(store.version()?)?;
        for (at, reason) in [
            (yesterday, coderim_ingest::UNRESOLVED_BASELINE),
            (Timestamp::now(), coderim_ingest::OVERSIZED_RECORD),
        ] {
            write.evidence(
                "layout",
                &coderim_ingest::Evidence {
                    occurred_ms: at.as_millisecond(),
                    sub_ms_ns: 0,
                    position: 0,
                    reason: reason.into(),
                },
            )?;
        }
        write.commit()?;
    }
    app.local("codex", jobs::Operation::Reopen);
    settle(app)?;
    transition(app, Action::Command("usage/overview".into()))?;
    for (ko, label) in [(true, "week-coverage-ko"), (false, "week-coverage-en")] {
        app.prefs.ko = ko;
        extras.push((label, app.render()));
    }
    transition(app, Action::Command("usage/open/usage".into()))?;
    for (ko, label) in [(true, "partial-range-ko"), (false, "partial-range-en")] {
        app.prefs.ko = ko;
        extras.push((label, app.render()));
    }
    transition(app, Action::Command("bucket/5".into()))?;
    for (ko, label) in [(true, "partial-day-ko"), (false, "partial-day-en")] {
        app.prefs.ko = ko;
        extras.push((label, app.render()));
    }
    Ok(())
}

// Block a real write to a synthetic directory, then restore the original
// destination without replacing or deleting any file.
fn failed_export(app: &mut App) -> Result<()> {
    let original = std::mem::replace(&mut app.paths.snapshot, app.paths.root.clone());
    let blocked = app.publish().is_err();
    app.paths.snapshot = original;
    if !blocked || !app.pending_writes.snapshot() {
        return Err("Expected a retryable snapshot error".into());
    }
    Ok(())
}

// Exercise the same AppKit actions as a user starting with an empty Mac,
// including the transition from setup to two auto-detected tools.
fn local_controls(
    root: PathBuf,
    frames: &[DesktopState],
    extras: &[(&str, DesktopState)],
) -> Result<()> {
    let (mut app, codex, claude) = fresh_local(root)?;
    settle(&mut app)?;
    let mut available = false;
    let result = coderim_macos::verify_layout(frames, extras, app.render(), |action| {
        if action == Action::Command("detect-local".into()) {
            app.paths.codex = codex.clone();
            app.paths.claude = claude.clone();
            available = true;
        }
        if action == Action::OpenSection(Section::Diagnostics) {
            failed_export(&mut app).map_err(|e| e.to_string())?;
        }
        let frame = transition(&mut app, action).map_err(|e| e.to_string())?;
        if !available && (!app.prefs.monitors.is_empty() || !app.services.is_empty()) {
            return Err("Setup alone enabled monitoring".into());
        }
        if available
            && (app.prefs.ordered != ["codex", "claude"]
                || app.prefs.ordered.iter().any(|id| {
                    let monitor = &app.prefs.monitors[id];
                    app.prefs.allows_limits(id)
                        || !app.prefs.collects(id)
                        || monitor.selected.is_some()
                        || !monitor.accounts.is_empty()
                        || monitor.account_history
                }))
        {
            return Err("Local controls changed device-only defaults".into());
        }
        Ok(frame)
    });
    let stopped = app.stop();
    result?;
    if !stopped {
        return Err("Local control worker shutdown failed".into());
    }
    Ok(())
}

fn fresh_local(root: PathBuf) -> Result<(App, PathBuf, PathBuf)> {
    let mut paths = seed(root, Profile::Mac)?;
    // Start without either tool and then expose only the two freshly
    // generated fixture directories. Both discovery states use real models.
    let codex = std::mem::replace(&mut paths.codex, paths.home.join("uninstalled-codex"));
    let claude = std::mem::replace(&mut paths.claude, paths.home.join("uninstalled-claude"));
    let mut app = App::open(paths, mpsc::channel().0, Some(Arc::new(Empty)), |_| {
        Err(Failure::Unsupported)
    })?;
    app.effect = None;
    app.prefs.ko = true;
    app.automatic_updates = Some(coderim_presentation::focus::UpdateMode::Install);
    app.prefs.cadence = Cadence::Automatic;
    app.prefs.save(&app.paths.root)?;
    app.local_profiles.lookup = Some(|request| {
        if request.id == "claude" {
            return Err(Failure::NeedsAuth);
        }
        Ok(providers::LocalSignIn::Account(providers::Identity {
            label: "alex@example.com".into(),
            workspace: "Pro".into(),
            scope: "a".repeat(64),
        }))
    });
    app.start();
    Ok((app, codex, claude))
}

/// Exercise automatic discovery using isolated synthetic profiles.
fn local_layouts(root: PathBuf, extras: &mut Vec<(&'static str, DesktopState)>) -> Result<()> {
    let (mut app, codex, claude) = fresh_local(root)?;
    extras.push(("local-checking-ko", app.render()));
    settle(&mut app)?;
    extras.push(("local-empty-ko", app.render()));
    for (label, action) in [
        (
            "local-setup-search-ko",
            Action::Search("클로드 설정".into()),
        ),
        (
            "local-setup-claude-ko",
            Action::SelectProvider("claude".into()),
        ),
        (
            "local-setup-codex-ko",
            Action::SelectProvider("codex".into()),
        ),
        (
            "local-setup-optout-ko",
            Action::Command("auto-detect/codex".into()),
        ),
    ] {
        extras.push((label, transition(&mut app, action)?));
    }
    app.prefs.mobile_paired = true;
    extras.push(("local-setup-paired-ko", app.render()));
    app.prefs.mobile_paired = false;
    transition(&mut app, Action::Command("auto-detect/codex".into()))?;
    transition(&mut app, Action::OpenSection(Section::General))?;
    transition(&mut app, Action::Search(String::new()))?;
    if !app.services.is_empty() || !app.prefs.monitors.is_empty() {
        return Err("Browsing setup should not register a service".into());
    }
    app.paths.codex = codex;
    app.paths.claude = claude;
    app.check_first_use();
    settle(&mut app)?;
    if app.prefs.ordered != ["codex", "claude"]
        || app.prefs.ordered.iter().any(|id| {
            app.prefs.allows_limits(id)
                || app.prefs.monitors[id].selected.is_some()
                || !app.prefs.monitors[id].accounts.is_empty()
        })
    {
        return Err("Automatic discovery should only enable device history".into());
    }
    extras.push(("local-general-ko", app.render()));
    app.incomplete_clear.insert("codex".into());
    extras.push(("local-recovery-ko", app.render()));
    app.incomplete_clear.clear();
    for (label, action) in [
        (
            "local-search-usage-ko",
            Action::Search("클로드 사용량 보기".into()),
        ),
        ("local-search-cache-ko", Action::Search("캐시".into())),
        (
            "local-search-account-ko",
            Action::Search("코덱스 한도".into()),
        ),
        (
            "local-search-empty-ko",
            Action::Search("비어 있는 검색".into()),
        ),
        ("local-search-cleared-ko", Action::Search(String::new())),
        (
            "local-advanced-ko",
            Action::Command("expand/advanced".into()),
        ),
        ("local-overview-ko", Action::OpenSection(Section::Usage)),
        (
            "local-history-setup-ko",
            Action::Command("overview-history/setup".into()),
        ),
        ("local-history-back-ko", Action::OpenSection(Section::Usage)),
        ("local-limits-ko", Action::Command("usage/limits".into())),
        (
            "local-providers-ko",
            Action::OpenSection(Section::Providers),
        ),
        ("local-codex-ko", Action::SelectProvider("codex".into())),
        (
            "local-expanded-ko",
            Action::Command("expand/storage".into()),
        ),
        (
            "local-connection-ko",
            Action::Command("expand/connection".into()),
        ),
        ("local-options-ko", Action::Command("expand/history".into())),
        ("local-claude-ko", Action::SelectProvider("claude".into())),
        (
            "local-statusline-ko",
            Action::Command("expand/statusline".into()),
        ),
        ("local-notch-ko", Action::OpenSection(Section::Notch)),
        (
            "local-notch-codex-ko",
            Action::Command("notch-hide/claude".into()),
        ),
        (
            "local-notch-empty-ko",
            Action::Command("notch-provider/codex".into()),
        ),
        ("local-notch-all-ko", Action::Command("notch-all".into())),
        (
            "local-diagnostics-ko",
            Action::OpenSection(Section::Diagnostics),
        ),
        (
            "local-diagnostics-open-ko",
            Action::Command("records-expand/codex".into()),
        ),
        (
            "local-diagnostics-both-ko",
            Action::Command("records-expand/claude".into()),
        ),
        ("local-about-ko", Action::OpenSection(Section::Information)),
    ] {
        extras.push((label, transition(&mut app, action)?));
    }
    app.inspection.expanded.clear();
    failed_export(&mut app)?;
    extras.push((
        "local-save-retry-ko",
        transition(&mut app, Action::OpenSection(Section::Diagnostics))?,
    ));
    transition(&mut app, Action::Command("retry-exports".into()))?;
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root)?;
    app.local_profiles.lookup = Some(|_| {
        Ok(providers::LocalSignIn::Account(providers::Identity {
            label: format!("{}@example.invalid", "very-long-synthetic-user".repeat(4)),
            workspace: "Workspace for testing desktop accessibility".into(),
            scope: "b".repeat(64),
        }))
    });
    app.discover_profile(Source::Codex, Duration::ZERO);
    settle(&mut app)?;
    app.dispatch(Action::OpenSection(Section::Usage))?;
    for (name, action) in [
        ("long-overview", Action::Command("usage/overview".into())),
        ("long-providers", Action::OpenSection(Section::Providers)),
        ("long-general", Action::OpenSection(Section::General)),
        ("long-codex", Action::SelectProvider("codex".into())),
    ] {
        extras.push((name, transition(&mut app, action)?));
    }
    app.local_profiles.lookup = Some(|_| {
        Ok(providers::LocalSignIn::Method(
            providers::CodexSignIn::ApiKey,
        ))
    });
    app.discover_profile(Source::Codex, Duration::ZERO);
    settle(&mut app)?;
    extras.push((
        "method-general",
        transition(&mut app, Action::OpenSection(Section::General))?,
    ));
    app.dispatch(Action::SelectProvider("codex".into()))?;
    app.dispatch(Action::Command("pause/codex".into()))?;
    extras.push((
        "disabled-general",
        transition(&mut app, Action::OpenSection(Section::General))?,
    ));
    if !app.stop() {
        return Err("Local layout worker shutdown failed".into());
    }
    Ok(())
}
