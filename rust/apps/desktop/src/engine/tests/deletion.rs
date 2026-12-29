use super::*;

#[test]
fn abrupt_exit_after_confirm_does_not_restore_deleted_rows() {
    const PARENT: &str = "CODERIM_TEST_CLEAR_PARENT";
    if let Some(dir) = std::env::var_os(PARENT) {
        let profile = match std::env::var("CODERIM_TEST_CLEAR_PROFILE").as_deref() {
            Ok("windows") => Profile::Windows,
            Ok("macos") => Profile::Mac,
            _ => unreachable!(),
        };
        let temp = tempfile::tempdir_in(dir).unwrap();
        let paths = paths(&temp, profile);
        input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 1);
        let published = app.render().widget_revision.publication;
        let (_keep, wait) = mpsc::channel::<()>();
        assert!(app.writer.submit(move || {
            let _ = wait.recv_timeout(Duration::from_secs(30));
        }));
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        assert!(app.clearing.contains("codex"));
        assert!(app.render().widget_revision.invalidation > published);
        let public = contract::read_snapshot(&paths.snapshot, profile).unwrap();
        assert!(public.providers[0].local_usage.is_none() && public.providers[0].history.is_none());
        // No Drop, App::stop or background task gets to complete the clear.
        std::process::exit(37);
    }
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let command_name = std::thread::current().name().unwrap().to_owned();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &command_name, "--nocapture"])
            .env(PARENT, dir.path())
            .env(
                "CODERIM_TEST_CLEAR_PROFILE",
                if profile == Profile::Mac {
                    "macos"
                } else {
                    "windows"
                },
            )
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(37), "{child:?}");
        let home = fs::read_dir(dir.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let paths = paths_at(home, profile);
        let before = Store::read_only(&paths.db(Source::Codex), Source::Codex).unwrap();
        assert_eq!(before.event_count().unwrap(), 1);
        drop(before);
        let mut app = build(paths.clone(), Arc::default());
        pump(&mut app);
        command(&mut app, "retry");
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 0);
        assert!(!rendered(&app).contains("Orion"));
        assert!(paths.codex.join("sessions/session.jsonl").is_file());
        assert!(app.stop());
    }
}

#[test]
fn interrupted_publication_is_retried_once_without_erasing_new_usage() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let log = input(&paths);
        let mut app = build(paths.clone(), Arc::default());
        app.dispatch(Action::Connect("codex".into())).unwrap();
        pump(&mut app);
        assert_eq!(app.stats["codex"].events, 1);
        let before = app.render().widget_revision;
        assert_ne!(before.publication, 0);
        app.paths.snapshot = paths.root.clone();
        command(&mut app, "clear/codex");
        command(&mut app, "confirm");
        pump(&mut app);
        assert!(app.incomplete_clear.contains("codex"));
        assert_eq!(app.render().widget_revision, before);
        assert!(app.banner.contains("Deletion pending"));
        assert!(
            contract::read_snapshot(&paths.snapshot, profile)
                .unwrap()
                .providers[0]
                .local_usage
                .is_some()
        );
        let untouched = Store::read_only(&paths.db(Source::Codex), Source::Codex).unwrap();
        assert_eq!(untouched.version().unwrap().epoch, 0);
        assert_eq!(untouched.event_count().unwrap(), 1);
        drop(untouched);
        assert!(crate::erasure::pending(&paths.root, Source::Codex).unwrap());
        app.dispatch(Action::OpenSection(Section::Usage)).unwrap();
        assert!(app.analysis.is_none() && !app.query_job.busy());
        app.dispatch(Action::OpenSection(Section::Diagnostics))
            .unwrap();
        assert!(rendered(&app).contains("Retry interrupted deletion"));
        let marker = paths.root.join(".clear-codex.json");
        let receipt = fs::read(&marker).unwrap();
        if profile == Profile::Mac {
            app.paths.snapshot = paths.snapshot.clone();
            command(&mut app, "clear/codex");
            command(&mut app, "confirm");
            pump(&mut app);
            assert!(!app.clear_pending("codex"));
            let after = app.render().widget_revision;
            assert!(after.invalidation > before.publication);
            assert!(after.publication >= after.invalidation);
            assert!(app.stop());
            drop(app);
        } else {
            assert!(!app.stop());
            drop(app);
            let lock = history::exclusive(&paths.root).unwrap();
            assert!(matches!(
                crate::recovery::resume(&lock, &paths.root, profile),
                Err(coderim_migration::Error::PendingClear)
            ));
            crate::recovery::resume(&lock, &paths.snapshot, profile).unwrap();
        }
        assert!(!marker.exists());
        // Restore the just-completed receipt only, modeling interruption
        // immediately after committing the new epoch and before unlink.
        fs::write(&marker, receipt).unwrap();
        let mut history = History::open(&paths.root, Source::Codex, profile).unwrap();
        let version = history.store.version().unwrap();
        assert_eq!(version.epoch, 1);
        assert_eq!(history.store.event_count().unwrap(), 0);
        let stamp = Timestamp::from_millisecond(version.cutoff_ms.unwrap() + 5_000).unwrap();
        let folder = log.parent().unwrap();
        fs::write(
            folder.join("after.jsonl"),
            analysis::usage_log("after-commit", "/synthetic/Fern", 222, stamp),
        )
        .unwrap();
        history
            .refresh(&[folder.to_owned()], stamp.as_millisecond() + 1_000)
            .unwrap();
        assert_eq!(history.store.event_count().unwrap(), 1);
        drop(history);
        let lock = history::exclusive(&paths.root).unwrap();
        crate::recovery::resume(&lock, &paths.snapshot, profile).unwrap();
        crate::recovery::resume(&lock, &paths.snapshot, profile).unwrap();
        assert!(!crate::erasure::pending(&paths.root, Source::Codex).unwrap());
        let row = contract::read_snapshot(&paths.snapshot, profile)
            .unwrap()
            .providers
            .remove(0);
        assert!(row.local_usage.is_none() && row.history.is_none());
        let reopened = Store::read_only(&paths.db(Source::Codex), Source::Codex).unwrap();
        assert_eq!(reopened.version().unwrap().epoch, 1);
        assert_eq!(reopened.event_count().unwrap(), 1);
    }
}

#[test]
fn changed_database_or_receipt_cannot_erase_the_replacement_or_clear_its_projection() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = paths(&dir, profile);
        let folder = input(&paths).parent().unwrap().to_owned();
        let lock = history::exclusive(&paths.root).unwrap();
        let mut original = History::open(&paths.root, Source::Codex, profile).unwrap();
        original
            .refresh(
                std::slice::from_ref(&folder),
                Timestamp::now().as_millisecond(),
            )
            .unwrap();
        drop(original);
        let ticket = crate::erasure::Clear::stage(&lock, Source::Codex, false).unwrap();
        assert!(crate::erasure::Clear::stage(&lock, Source::Codex, false).is_err());
        let now = Timestamp::now();
        let zone = TimeZone::UTC;
        let bounds = Bounds::at(now.as_millisecond(), zone.clone(), WeekStart::Monday).unwrap();
        assert!(crate::offline::recover(&paths.root, bounds, &zone).is_err());
        let old = paths.root.join("held");
        let active = paths.root.join(coderim_migration::ACTIVE);
        fs::rename(&active, &old).unwrap();
        let mut replacement = History::open(&paths.root, Source::Codex, profile).unwrap();
        replacement
            .refresh(&[folder], now.as_millisecond())
            .unwrap();
        assert_eq!(replacement.store.event_count().unwrap(), 1);
        history::publish(
            &paths.snapshot,
            profile,
            vec![replacement.project(bounds, &zone).unwrap()],
            now,
        )
        .unwrap();
        let before = fs::read(&paths.snapshot).unwrap();
        assert!(
            ticket
                .finish(&lock, || panic!("published a different store"))
                .is_err()
        );
        assert!(crate::recovery::resume(&lock, &paths.snapshot, profile).is_err());
        assert!(crate::erasure::Clear::stage(&lock, Source::Codex, true).is_err());
        assert_eq!(replacement.store.event_count().unwrap(), 1);
        assert_eq!(replacement.store.version().unwrap().epoch, 0);
        assert_eq!(fs::read(&paths.snapshot).unwrap(), before);
        drop(replacement);
        fs::rename(&active, paths.root.join("second")).unwrap();
        fs::rename(&old, &active).unwrap();
        let receipt = paths.root.join(".clear-codex.json");
        let original_receipt = fs::read(&receipt).unwrap();
        fs::write(&receipt, b"{").unwrap();
        assert!(crate::recovery::resume(&lock, &paths.snapshot, profile).is_err());
        let original = Store::read_only(&paths.db(Source::Codex), Source::Codex).unwrap();
        assert_eq!(original.event_count().unwrap(), 1);
        assert_eq!(fs::read(&paths.snapshot).unwrap(), before);
        fs::write(&receipt, original_receipt).unwrap();
        crate::recovery::resume(&lock, &paths.snapshot, profile).unwrap();
        assert_eq!(original.event_count().unwrap(), 0);
        assert!(!receipt.exists());
    }
}
