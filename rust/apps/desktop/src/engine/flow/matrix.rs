//! Render production section models with the isolated no-network flow vault.
use super::*;
pub(crate) fn layout(root: PathBuf) -> Result<()> {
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
        ("analytics", Action::OpenSection(Section::Usage)),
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
    if !app.stop() {
        return Err("Layout worker shutdown failed".into());
    }
    coderim_macos::verify_layout(&frames, &extras)?;
    Ok(())
}
