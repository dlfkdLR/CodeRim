// Inserted only into the isolated --self-test-layout copy by ui.py.
use super::*;

pub(crate) fn layout(root: PathBuf) -> Result<()> {
    let paths = seed(root, Profile::Mac)?;
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths, wake, Some(Arc::new(Empty)), reading)?;
    app.effect = None;
    app.prefs.cadence = Cadence::Manual;
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root)?;
    app.start();
    let initial = app.render();
    let empty = transition(&mut app, Action::OpenSection(Section::Usage))?;
    let nothing = transition(&mut app, Action::OpenSection(Section::Providers))?;
    for id in ["codex", "claude"] {
        app.dispatch(Action::Connect(id.into()))?;
        settle(&mut app)?;
    }
    app.dispatch(Action::Command("source/codex".into()))?;
    settle(&mut app)?;
    app.prefs.thresholds = true;
    app.prefs.mobile_name = "Test Mac".into();
    let mut frames = Vec::new();
    for ko in [false, true] {
        app.prefs.ko = ko;
        app.prefs.save(&app.paths.root)?;
        for section in Section::ALL {
            let mut model = transition(&mut app, Action::OpenSection(section))?;
            // Keep fixture-specific machine paths out of all pixels and measurements.
            for row in &mut model.rows {
                row.detail = row
                    .detail
                    .replace(app.paths.root.to_str().unwrap(), "/synthetic/CodeRim");
            }
            frames.push(model);
        }
    }
    let mut extras = vec![("start", initial), ("empty", empty), ("nothing", nothing)];
    app.prefs.ko = false;
    app.prefs.save(&app.paths.root)?;
    let command = |name: &str| Action::Command(name.into());
    for (label, action) in [
        ("codex", Action::SelectProvider("codex".into())),
        ("claude", Action::SelectProvider("claude".into())),
        ("", Action::OpenSection(Section::Notch)),
        ("analytics", Action::OpenSection(Section::Usage)),
        ("model", command("usage/group/model")),
        ("", command("usage/group/tokens")),
        ("overview", command("usage/overview")),
        ("today", command("usage/open/today")),
        ("week", command("usage/range/week")),
        ("month", command("usage/range/month")),
        ("back", command("usage/back")),
        ("seven", command("usage/open/usage")),
        ("", command("usage/back")),
        ("limits", command("usage/limits")),
        ("alllimits", command("usage/all-limits")),
        ("", command("usage/all-limits")),
        ("", command("usage/analytics")),
        ("analytics30", command("usage/range/30")),
        ("analyticsall", command("usage/range/all")),
        ("", command("usage/range/7")),
        ("nosearch", Action::Search("xyznonexistent".into())),
        ("", Action::Search("".into())),
        ("bucket", command("bucket/6")),
        ("", command("usage/clear-date")),
        ("", command("usage/overview")),
        ("projects", command("usage/open/projects")),
        ("projects30", command("usage/range/30")),
        ("", command("usage/back")),
        ("sessions", command("usage/open/sessions")),
        ("sessionsall", command("usage/range/all")),
        ("", command("usage/back")),
        ("", command("source/claude")),
        ("claude-usage", command("usage/analytics")),
        ("claude-limits", command("usage/limits")),
        ("", command("source/codex")),
        ("picker", Action::OpenSection(Section::Providers)),
        ("search", Action::Search("aws".into())),
        ("nomatch", Action::Search("xyznonexistent".into())),
        ("bedrock", Action::SelectProvider("bedrock".into())),
        ("account", Action::OpenAccounts("codex".into())),
        ("", command("account-close")),
        ("privacy", Action::SetPrivacy(true)),
        ("", Action::OpenSection(Section::Usage)),
        ("private-usage", command("usage/analytics")),
        ("", Action::SetPrivacy(false)),
        ("", command("usage/limits")),
    ] {
        let frame = transition(&mut app, action)?;
        if !label.is_empty() {
            extras.push((label, frame));
        }
    }
    let service = app.services.get_mut("codex").unwrap();
    service.failure = Some(Failure::Unavailable);
    service.provider.limits.state = State::Stale;
    extras.push(("stale", app.render()));
    let service = app.services.get_mut("codex").unwrap();
    service.provider.limits.windows.clear();
    service.provider.limits.updated_at = None;
    service.provider.limits.state = State::Unavailable;
    service.provider.plan = None;
    extras.push(("failed", app.render()));
    if !app.stop() {
        return Err("Layout worker shutdown failed".into());
    }
    coderim_macos::verify_layout(&frames, &extras)?;
    Ok(())
}
