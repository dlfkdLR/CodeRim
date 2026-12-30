//! Exercise the real timer path with controlled input and no installed tools.
use super::*;

fn advance_minute(app: &mut App) {
    app.next_clock = Instant::now();
    app.tick();
    pump(app);
}

#[test]
fn first_session_or_new_tool_directory_is_picked_up_at_the_next_automatic_tick() {
    for first_login in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        if !first_login {
            fs::create_dir_all(&p.codex).unwrap();
        }
        let mut app = new(p.clone(), Arc::default());
        app.prefs.cadence = Cadence::Automatic;
        app.prefs.save(&p.root).unwrap();
        app.start();
        pump(&mut app);
        assert!(app.services.is_empty());
        let empty = app.render();
        assert!(
            empty
                .rows
                .iter()
                .any(|r| r.title == "No local services detected")
        );
        assert!(!empty.rows.iter().any(|r| r.title == "Checking this Mac…"));
        app.local_profiles.lookup =
            Some(|_| panic!("An unchanged empty tool must not launch again"));
        advance_minute(&mut app);
        assert!(app.services.is_empty());
        app.local_profiles.lookup =
            Some(|req| local_probe(req).map(providers::LocalSignIn::Account));
        if first_login {
            fixture(&p.codex, "b@example.invalid");
        } else {
            input(&p);
        }
        advance_minute(&mut app);
        assert_eq!(app.prefs.ordered, ["codex"], "first_login={first_login}");
        assert!(!app.prefs.allows_limits("codex") && app.prefs.collects("codex"));
        assert_eq!(app.local_profiles.identity("codex").is_some(), first_login);
        if !first_login {
            assert!(app.stats["codex"].events > 0);
        }
        assert!(app.stop());
    }
}

#[test]
fn first_claude_sign_in_does_not_need_a_session_or_an_extra_poll() {
    for explicit in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut p = paths(&dir, Profile::Mac);
        p.claude = p.home.join(".claude");
        p.claude_override = explicit;
        if explicit {
            fs::create_dir_all(&p.claude).unwrap();
        }
        let mut app = new(p.clone(), Arc::default());
        app.local_profiles.lookup = Some(providers::local_sign_in);
        app.prefs.cadence = Cadence::Automatic;
        app.prefs.save(&p.root).unwrap();
        app.start();
        pump(&mut app);
        assert!(app.services.is_empty());
        let root = if explicit { &p.claude } else { &p.home };
        let label = "new@example.invalid";
        fs::write(
            root.join(".claude.json"),
            serde_json::json!({"oauthAccount":{
                "accountUuid":label,"organizationUuid":"test","emailAddress":label
            }})
            .to_string(),
        )
        .unwrap();
        advance_minute(&mut app);
        assert_eq!(app.prefs.ordered, ["claude"]);
        assert_eq!(app.local_profiles.identity("claude").unwrap().label, label);
        assert!(!app.prefs.allows_limits("claude"));
        assert!(app.stop());
    }
}

#[test]
fn returning_to_the_app_refreshes_sign_in_without_replacing_search_or_the_selected_screen() {
    use coderim_presentation::focus::SystemStatus;
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    app.start();
    pump(&mut app);
    app.dispatch(Action::Search("cached input".into())).unwrap();
    assert_eq!(app.search, "cached input");
    let page = app.render();
    fixture(&p.codex, "a@example.invalid");
    // A continuous stream of system status updates is debounced.
    let status = Action::SystemStatus(SystemStatus::default());
    app.dispatch(status.clone()).unwrap();
    assert!(!app.local_profiles.checking("codex"));
    app.local_profiles.forget("codex");
    app.dispatch(status.clone()).unwrap();
    assert!(app.local_profiles.checking("codex"));
    pump(&mut app);
    assert!(app.services.contains_key("codex"));
    assert_eq!(app.search, "cached input");
    assert_eq!(app.render().section, page.section);
    assert_eq!(app.render().rows, page.rows);
    app.dispatch(status).unwrap();
    assert!(!app.local_profiles.checking("codex"));
    assert!(app.stop());
}

#[test]
fn a_pending_timer_obeys_a_subsequent_switch_to_manual_refresh() {
    use coderim_presentation::focus::SystemStatus;
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    let mut app = new(p.clone(), Arc::default());
    app.start();
    pump(&mut app);
    fixture(&p.codex, "a@example.invalid");
    app.check_first_use();
    assert!(app.local_profiles.first_use.busy());
    app.prefs.cadence = Cadence::Manual;
    app.prefs.save(&p.root).unwrap();
    pump(&mut app);
    app.local_profiles.forget("codex");
    app.dispatch(Action::SystemStatus(SystemStatus::default()))
        .unwrap();
    advance_minute(&mut app);
    assert!(app.services.is_empty());
    assert!(!p.db(Source::Codex).exists());
    app.dispatch(Action::Refresh).unwrap();
    pump(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(app.stop());
}

#[test]
fn a_failed_login_check_is_distinct_from_no_tools_and_recovers_without_auto_enabling_quota() {
    let dir = tempfile::tempdir().unwrap();
    let p = paths(&dir, Profile::Mac);
    fixture(&p.codex, "a@example.invalid");
    let mut app = new(p.clone(), Arc::default());
    let lookup = app.local_profiles.lookup;
    app.local_profiles.lookup = Some(|_| Err(Failure::AccessDenied));
    app.start();
    pump(&mut app);
    let first = rendered(&app);
    assert!(first.contains("Couldn’t check Codex sign-in") && first.contains("executable path"));
    assert!(!first.contains("No local services detected") && !first.contains("a@example.invalid"));
    input(&p);
    advance_minute(&mut app);
    assert_eq!(app.prefs.ordered, ["codex"]);
    assert!(app.stats["codex"].events > 0);
    app.dispatch(Action::OpenAccounts("codex".into())).unwrap();
    let current = app.render().accounts.unwrap().local.unwrap();
    assert!(!current.verified && current.profile.detail.contains("executable path"));
    app.local_profiles.lookup = lookup;
    command(&mut app, "account-detect");
    pump(&mut app);
    let verified = app.render().accounts.unwrap().local.unwrap();
    assert!(verified.verified && verified.profile.title == "a@example.invalid");
    assert!(app.login_problem("codex").is_none() && !app.prefs.allows_limits("codex"));
    assert!(app.stop());
}

#[test]
fn excluded_backups_cannot_trigger_registration_or_a_periodic_login() {
    let tmp = tempfile::tempdir().unwrap();
    let p = paths(&tmp, Profile::Mac);
    for root in p
        .folders(Source::Codex)
        .into_iter()
        .chain(p.folders(Source::Claude))
    {
        for entry in [
            ".saved.jsonl",
            ".backup/cache.jsonl",
            "Copy.app/Contents/test.jsonl",
            "Notes.rtfd/trace.jsonl",
        ] {
            let file = root.join(entry);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"{}\n").unwrap();
        }
    }
    let mut app = new(p.clone(), Arc::default());
    app.start();
    pump(&mut app);
    assert!(app.prefs.ordered.is_empty() && app.prefs.monitors.is_empty());
    app.local_profiles.lookup = Some(|_| panic!("Backups cannot trigger another tool lookup"));
    advance_minute(&mut app);
    assert!(app.services.is_empty());
    assert!(!p.db(Source::Codex).exists() && !p.db(Source::Claude).exists());
    assert!(app.stop());
}

#[test]
fn eligible_first_use_reaches_deep_archives_and_the_last_log_in_a_busy_folder() {
    for busy in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let p = paths(&dir, Profile::Mac);
        let root = p.codex.join("archived_sessions");
        fs::create_dir_all(&root).unwrap();
        let mut app = new(p.clone(), Arc::default());
        app.start();
        pump(&mut app);
        assert!(app.services.is_empty());
        let target = if busy {
            // Locate the last directory entry on this filesystem, whose
            // enumeration order need not be lexical or insertion order.
            for index in 0..340 {
                fs::write(root.join(format!("session-{index:04}.jsonl")), b"").unwrap();
            }
            fs::read_dir(&root).unwrap().last().unwrap().unwrap().path()
        } else {
            let folder = root.join("imported/old/2026/01/28/afternoon");
            fs::create_dir_all(&folder).unwrap();
            folder.join("session.jsonl")
        };
        let file = input(&p);
        fs::copy(&file, &target).unwrap();
        fs::remove_file(file).unwrap();
        if busy {
            app.dispatch(Action::Refresh).unwrap();
            pump(&mut app);
        } else {
            advance_minute(&mut app);
        }
        assert_eq!(app.prefs.ordered, ["codex"], "busy {busy}");
        assert_eq!(
            app.services["codex"]
                .provider
                .local_usage
                .as_ref()
                .unwrap()
                .totals[&Period::AllTime]
                .total(),
            1200
        );
        assert!(
            !app.prefs.allows_limits("codex") && app.local_profiles.identity("codex").is_none()
        );
        assert!(app.stop());
    }
}
