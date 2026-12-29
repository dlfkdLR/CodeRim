use super::*;
use crate::activity::{Observer, Sources};
use coderim_storage::{Collector, Store};

const NOW: i64 = 1_768_478_400_000;
const LOG: &str = r#"{"type":"session_meta","payload":{"id":"local","model":"gpt-5.5","cwd":"/tmp/.codex"}}
{"type":"event_msg","timestamp":"2026-01-15T11:00:00Z","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":200},"total_token_usage":{"input_tokens":1000,"cached_input_tokens":400,"output_tokens":200}}}}
"#;

fn sources(root: &Path, platform: Platform) -> Sources {
    Sources {
        platform,
        codex: Some(root.to_owned()),
        claude: None,
        opencode: None,
        records: root.to_owned(),
    }
}

fn load(root: &Path) -> Catalog {
    let (rollouts, _) = Rollouts::discover(root);
    Catalog::load(root, Platform::Mac, None, NOW, &BTreeMap::new(), &rollouts)
}

#[test]
fn clear_then_archive_cannot_resurrect_a_detailed_or_index_only_session() {
    for platform in [Platform::Mac, Platform::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let db = Connection::open(root.join("state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, title TEXT, created_at INTEGER, updated_at INTEGER,
                 archived INTEGER DEFAULT 0, tokens_used INTEGER, rollout_path TEXT);
             INSERT INTO threads(id,title,created_at,updated_at,tokens_used,rollout_path) VALUES
                 ('local','Former local',1768474000,1768474700,8800,'sessions/log.jsonl'),
                 ('remote','Former remote',1768474500,1768474650,9999,NULL);",
        )
        .unwrap();
        fs::create_dir(root.join("sessions")).unwrap();
        let log = root.join("sessions/log.jsonl");
        fs::write(&log, LOG).unwrap();
        let mut store = Store::open(&root.join("codex.sqlite"), Source::Codex).unwrap();
        let mut collector = Collector::new(&[11; 32]);
        collector.platform = platform;
        collector.collect(&mut store, &log, NOW).unwrap();
        let inputs = sources(root, platform);
        let mut observer = Observer::default();
        let before = observer.scan(&inputs, NOW, true);
        assert_eq!(before.catalog.len(), 2);
        assert!(!before.catalog[0].index_only);
        assert_eq!(before.catalog[0].tokens, Some(1200));
        assert!(before.catalog[1].index_only);
        assert_eq!(before.catalog[1].tokens, Some(9999));

        let cutoff = store.clear(NOW).unwrap().cutoff_ms;
        assert_eq!(cutoff, Some(NOW));
        db.execute_batch(
            "UPDATE threads SET archived=1, updated_at=1768478420;
             INSERT INTO threads(id,title,created_at,updated_at,tokens_used) VALUES
                 ('atcutoff','At cutoff',1768478400,1768478420,1200),
                 ('unknown','No creation time',NULL,1768478420,100),
                 ('fresh','New only',1768478401,1768478420,1234);",
        )
        .unwrap();
        // Even if the log was subsequently removed, the old cumulative
        // counter is still ineligible. This is not an existence-only rule.
        fs::remove_file(&log).unwrap();
        let now = NOW + 20_000;
        let names = codex_names(root, platform, cutoff, now);
        let key = session_key(Source::Codex, "fresh", platform);
        assert_eq!(
            names,
            BTreeMap::from([(key, ("New only".into(), String::new()))])
        );
        for after in [
            observer.scan(&inputs, now, false),
            Observer::default().scan(&inputs, now, true),
        ] {
            assert_eq!(after.catalog.len(), 1);
            let entry = &after.catalog[0];
            assert_eq!(entry.title, "New only");
            assert_eq!(entry.tokens, Some(1234));
            assert!(entry.index_only);
        }
        assert!(store.session_totals(now).unwrap().is_empty());
    }
}

#[test]
fn only_missing_rollouts_can_use_the_index_before_collection() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE threads(id TEXT, title TEXT, rollout_path TEXT, tokens_used INTEGER);
         INSERT INTO threads VALUES
             ('active','Active','sessions/arbitrary.jsonl',111),
             ('archived','Archived','old/stale-name.jsonl',222),
             ('windows','Windows','sessions\\third.jsonl',333),
             ('remote','Index','sessions/gone.jsonl',444);",
    )
    .unwrap();
    for folder in ["sessions", "archived_sessions"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    for log in [
        "sessions/arbitrary.jsonl",
        "sessions/third.jsonl",
        "archived_sessions/rollout-2026-01-14T09-12-32-archived.jsonl",
    ] {
        fs::write(root.join(log), []).unwrap();
    }
    let rows = load(root).items;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title, "Index");
    // A failed discovery cannot serve as evidence that there is no log.
    fs::rename(root.join("sessions"), root.join("moved")).unwrap();
    fs::write(root.join("sessions"), []).unwrap();
    assert!(load(root).items.is_empty());
}

#[test]
fn mixed_cell_types_and_invalid_counters_do_not_hide_good_neighbors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE threads(id, name, title, daybreak_enabled, archived, tokens_used,
                              updated_at_ms, created_at_ms);
         INSERT INTO threads VALUES
            ('a','','Valid fallback','true','1','100',1768478400000,1768478399000),
            ('b','   ','Second','FALSE','false',200,100,90),
            ('c',X'ff','Third',X'ab','invalid',1,200,100),
            ('d','Fourth','unused',1,0,1000000000000,90,80),
            ('future','Future',NULL,0,0,9,1768478400001,90),
            ('futurecreated','Future',NULL,0,0,9,NULL,1768478400001),
            ('zero','Zero',NULL,0,0,0,1,1),
            ('too-many','Large',NULL,0,0,1000000000001,1,1),
            ('invalid','Bad',NULL,0,0,'NaN',1,1),
            ('negative','Negative',NULL,0,0,-1,1,1),
            (NULL,'No ID',NULL,0,0,1,1,1);",
    )
    .unwrap();
    let rows = load(root).items;
    assert_eq!(
        rows.iter()
            .map(|row| row.title.as_str())
            .collect::<Vec<_>>(),
        ["Valid fallback", "Third", "Second", "Fourth"]
    );
    assert_eq!(rows[0].fast, Some(true));
    assert!(rows[0].archived);
    assert_eq!(rows[1].fast, None);
    assert_eq!(rows[2].fast, Some(false));
    assert!(!rows[2].archived);
    assert_eq!(rows[3].fast, Some(true));
}

#[test]
fn project_and_title_precedence_are_consistent_across_workers_and_the_chat_index() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        r#"CREATE TABLE threads(id TEXT, name TEXT, title TEXT, project_id TEXT, cwd TEXT, tokens_used INTEGER);
           CREATE TABLE projects(id TEXT, name TEXT);
           INSERT INTO projects VALUES ('demo','Synthetic Project'),('generic','.codex');
           INSERT INTO threads VALUES
             ('Local-Thread','','Saved chat','demo','/tmp/.codex',11),
             ('explicit','  Renamed chat ','Old label',NULL,'C:\dev\Folder\',22),
             ('desktop','', 'Earlier label',NULL,'/tmp/codex',33),
             ('projectless',NULL, '새 대화',NULL,'C:\Documents\Codex\2026-01-15\task',44),
             ('generic',NULL,'Single chat','generic','/tmp/.codex',55),
             ('long',printf('%0161d',1),'Brief',NULL,NULL,66),
             ('attachment','line'||char(10)||'break','# Files mentioned by the user: file',NULL,NULL,77),
             ('metadata',NULL,'Detailed title only',NULL,NULL,NULL);"#,
    ).unwrap();
    fs::create_dir(root.join("sqlite")).unwrap();
    let desktop = Connection::open(root.join("sqlite/codex-dev.db")).unwrap();
    desktop.execute_batch(
        "CREATE TABLE local_thread_catalog(thread_id TEXT, display_title TEXT, source_updated_at INTEGER);
         INSERT INTO local_thread_catalog VALUES
            ('desktop','Newest desktop name',10),('desktop','Old desktop name',2),
            ('explicit','Do not replace an explicit name',10);",
    ).unwrap();
    let rows = load(root).items;
    assert_eq!(rows.len(), 7);
    let row = |id: &str| rows.iter().find(|item| item.id == id).unwrap();
    assert_eq!(row("Local-Thread").project, "Synthetic Project");
    assert_eq!(row("explicit").title, "Renamed chat");
    assert_eq!(row("explicit").project, "Folder");
    assert_eq!(row("desktop").title, "Newest desktop name");
    assert!(row("projectless").project.is_empty());
    assert_eq!(row("generic").project, "Single chat");
    assert_eq!(row("long").title, "Brief");
    assert!(row("attachment").title.is_empty());
    assert_eq!(
        matching_chats(&rows, " project ", &TimeZone::UTC, true)
            .find(|(_, item)| item.project == "Synthetic Project")
            .unwrap()
            .1
            .id,
        "Local-Thread"
    );
    for platform in [Platform::Mac, Platform::Windows] {
        let key = session_key(Source::Codex, "Local-Thread", platform);
        let (names, matches) = codex_names_matching(root, platform, None, NOW, " LOCAL-thr ");
        assert_eq!(
            names[&key],
            ("Saved chat".to_owned(), "Synthetic Project".to_owned())
        );
        assert_eq!(
            names[&session_key(Source::Codex, "metadata", platform)].0,
            "Detailed title only"
        );
        assert_eq!(matches, BTreeSet::from([key.clone()]));
        let (_, by_key) = codex_names_matching(root, platform, None, NOW, &key.to_uppercase());
        assert_eq!(by_key, matches);
        assert!(
            codex_names_matching(root, platform, None, NOW, "  ")
                .1
                .is_empty()
        );
        assert!(!names.contains_key("Local-Thread"));
    }
}

#[test]
fn search_precedes_pagination_including_the_oldest_of_twenty_thousand_and_one_threads() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE threads(id TEXT, title TEXT, tokens_used INTEGER, updated_at_ms INTEGER);
         INSERT INTO threads VALUES ('old-thread','오래된 Search result',1,1704067200000);
         WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<20000)
            INSERT INTO threads SELECT 't-'||n,'Recent',n,1768478300000+n FROM seq;",
    )
    .unwrap();
    let rows = load(root).items;
    assert_eq!(rows.len(), 20001);
    assert_eq!(rows.last().unwrap().id, "old-thread");
    for needle in ["오래된 search", "OLD-THREAD", "2024-01-01 00:00"] {
        let found = matching_chats(&rows, needle, &TimeZone::UTC, true)
            .take(51)
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, 20000);
        assert_eq!(found[0].1.tokens, Some(1));
    }
    assert_eq!(
        matching_chats(&rows, "", &TimeZone::UTC, true)
            .skip(20000)
            .count(),
        1
    );
}

#[test]
fn visible_search_and_bounded_pages_preserve_indices_ties_and_last_page() {
    let utc = TimeZone::UTC;
    let seoul = TimeZone::get("Asia/Seoul").unwrap();
    let items = (0..155)
        .map(|i| IndexItem {
            key: format!("row-{i}"),
            title: if i % 3 == 0 { "Other" } else { "Résumé" }.into(),
            project: "Orion".into(),
            at: 1_704_153_600_000 - 1,
            index_only: i % 3 != 0,
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let count = |q, zone: &TimeZone, projects, time| {
        matching_visible_chats(&items, DisplaySearch::localized(q), zone, projects, time).count()
    };
    assert_eq!(count("Orion", &utc, false, true), 0);
    assert_eq!(count("ORION", &utc, true, true), 155);
    assert_eq!(count("2024-01-02", &utc, true, true), 0);
    assert_eq!(count("2024-01-02", &seoul, true, true), 155);
    assert_eq!(count("2024-01-02", &seoul, true, false), 0);
    for needle in ["", "Résumé", "missing", "row-151", "2024-01-01", "resume"] {
        let entries =
            || matching_chats(&items, needle, &utc, true).filter(|(_, row)| row.index_only);
        let all = entries().map(|(i, _)| i).collect::<Vec<_>>();
        for page in [0, 1, 2, 3, usize::MAX] {
            let shown = chat_page(entries(), page, std::num::NonZeroUsize::new(50).unwrap());
            let offset = page.min(all.len().saturating_sub(1) / 50) * 50;
            assert_eq!(shown.total, all.len());
            assert_eq!(shown.offset, offset);
            assert_eq!(shown.entries.len(), (all.len() - offset).min(50));
            assert!(
                shown
                    .entries
                    .iter()
                    .map(|(i, _)| i)
                    .eq(all.iter().skip(offset).take(50))
            );
        }
    }
}

#[test]
fn session_search_keeps_totals_and_limits_project_date_and_source_id_visibility() {
    use crate::analytics::{Selection, matching_session_indices, report_with_labels};
    use coderim_domain::periods::WeekStart;
    use coderim_storage::{Dimension, Query, SessionLabels};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let mut store = Store::open(&root.join("codex.sqlite"), Source::Codex).unwrap();
    let mut collector = Collector::new(&[11; 32]);
    collector.platform = Platform::Mac;
    let mut labels = SessionLabels {
        display_search: Some(DisplaySearch::localized),
        ..Default::default()
    };
    for (id, title, project) in [("local", "가격 분석", "Résumé"), ("other", "", "Pegasus")]
    {
        let path = root.join(format!("{id}.jsonl"));
        fs::write(&path, LOG.replace("local", id)).unwrap();
        collector.collect(&mut store, &path, NOW).unwrap();
        labels.names.insert(
            session_key(Source::Codex, id, Platform::Mac),
            (title.into(), project.into()),
        );
    }
    let zone = TimeZone::UTC;
    let now = Timestamp::from_millisecond(NOW)
        .unwrap()
        .to_zoned(zone.clone());
    for hidden in [false, true] {
        labels.hide_time = hidden;
        labels.hide_projects = hidden;
        let mut report = report_with_labels(
            &store,
            &now,
            WeekStart::Monday,
            Selection::default(),
            &labels,
        )
        .unwrap();
        let key = session_key(Source::Codex, "other", Platform::Mac);
        report.set_session_id_matches("source-only", [key.clone()].into());
        let find = |q, visible| {
            matching_session_indices(&report, &DisplaySearch::localized(q), &zone, visible)
        };
        assert_eq!(find("", true).len(), 2);
        assert_eq!(find("Pegasus", true).len(), usize::from(!hidden));
        assert!(find("Pegasus", false).is_empty());
        assert_eq!(
            find("resume", true).len(),
            usize::from(!hidden && cfg!(target_os = "macos"))
        );
        assert_eq!(
            find("가격", true).len(),
            usize::from(cfg!(target_os = "macos"))
        );
        assert_eq!(find("2026-01-15", true).len(), if hidden { 0 } else { 2 });
        assert_eq!(
            report.groups(Dimension::Session)[find("source-only", true)[0]].key,
            key
        );
        assert!(find("stale-source", true).is_empty());
        assert_eq!(report.data.usage.total(), 2400);
        assert_eq!(report.chart_tokens, 2400);
        for (search, expected) in [
            ("Pegasus", !hidden),
            ("resume", !hidden && cfg!(target_os = "macos")),
            ("분석", true),
        ] {
            let query = Query {
                labels: Some(&labels),
                search,
                ..Query::all(NOW)
            };
            assert_eq!(
                store.analyze(&query).unwrap().usage.total(),
                if expected { 1200 } else { 0 }
            );
        }
    }
}

#[test]
fn active_metadata_survives_until_the_first_recorded_token_without_becoming_an_index_row() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        r#"CREATE TABLE threads(id TEXT, name TEXT, title TEXT, source TEXT,
                                daybreak_enabled TEXT, reasoning_effort TEXT, tokens_used INTEGER);
           INSERT INTO threads VALUES
                ('live','Invalid'||char(0)||'partial','Running now','cli','TRUE','medium',0),
                ('worker','','','{"subagent":{"thread_spawn":{"agent_nickname":"Synthetic worker"}}}',NULL,NULL,1);"#,
    ).unwrap();
    fs::create_dir(root.join("sessions")).unwrap();
    fs::write(
        root.join("sessions/live.jsonl"),
        r#"{"type":"session_meta","payload":{"id":"live","cwd":"/tmp/.codex"}}
{"type":"event_msg","timestamp":"2026-01-15T11:59:55Z","payload":{"type":"task_started"}}
"#,
    )
    .unwrap();
    let _store = Store::open(&root.join("codex.sqlite"), Source::Codex).unwrap();
    let observed = Observer::default().scan(&sources(root, Platform::Mac), NOW, true);
    assert_eq!(observed.catalog.len(), 1);
    assert_eq!(observed.catalog[0].title, "Synthetic worker");
    assert_eq!(observed.sessions.len(), 1);
    let live = &observed.sessions[0];
    assert_eq!(live.title, "Running now");
    assert_eq!(live.fast, Some(true));
    assert_eq!(live.effort.as_deref(), Some("medium"));
    assert_eq!(live.tokens, None);
    let debug = format!("{observed:?}");
    for private in [
        "Running now",
        "Synthetic worker",
        live.key.as_str(),
        &live.id,
    ] {
        assert!(!debug.contains(private));
    }
}

#[test]
fn ephemeral_project_keys_distinguish_same_name_projects_under_generic_directories() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let db = Connection::open(root.join("state_5.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TABLE threads(id TEXT, project_id TEXT, cwd TEXT, created_at_ms INTEGER);
         CREATE TABLE projects(id TEXT, name TEXT);
         INSERT INTO projects VALUES ('alpha','Shared'),('beta','Shared');
         INSERT INTO threads VALUES
            ('one','alpha','/tmp/.codex',21),
            ('two','alpha','',22),
            ('three','beta','/tmp/.codex',23),
            ('blank',' ','/tmp/.codex',24),
            ('dangling','missing-name','/tmp/.codex',24),
            ('old','alpha','/tmp/.codex',20),
            ('missing',NULL,NULL,25),
            ('path','/tmp/.codex','/tmp/.codex',26);",
    )
    .unwrap();
    for platform in [Platform::Mac, Platform::Windows] {
        let session = |id| session_key(Source::Codex, id, platform);
        let (names, matches, groups) = codex_labels_matching(root, platform, Some(20), 30, "ONE");
        assert_eq!(matches, BTreeSet::from([session("one")]));
        assert_eq!(names[&session("two")].1, "Shared");
        assert_eq!(names[&session("three")].1, "Shared");
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[&session("one")], groups[&session("two")]);
        assert_ne!(groups[&session("one")], groups[&session("three")]);
        for key in groups.values() {
            let digest = key.strip_prefix("index-").unwrap();
            assert_eq!(digest.len(), 64);
            assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        }
        assert_eq!(
            groups,
            codex_labels_matching(root, platform, Some(20), 30, "").2
        );
    }
}

#[test]
fn saved_project_selection_and_title_search_round_trip_to_only_recorded_events() {
    use coderim_storage::{Dimension, Query, SessionLabels};
    for platform in [Platform::Mac, Platform::Windows] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let db = Connection::open(root.join("state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT, project_id TEXT, cwd TEXT, name TEXT, title TEXT, tokens_used INTEGER);
             CREATE TABLE projects(id TEXT, name TEXT);
             INSERT INTO projects VALUES ('demo','Synthetic Project'),('other','Another Project');
             INSERT INTO threads VALUES
                ('local','demo','/tmp/.codex','','Chosen title',1200),
                ('second','other','/tmp/.codex',NULL,'Second chat',1200),
                ('remote','demo','/tmp/.codex',NULL,'Chosen title',9999);",
        ).unwrap();
        let mut store = Store::open(&root.join("codex.sqlite"), Source::Codex).unwrap();
        let mut collector = Collector::new(&[11; 32]);
        collector.platform = platform;
        for id in ["local", "second"] {
            let file = root.join(format!("{id}.jsonl"));
            fs::write(&file, LOG.replace("local", id)).unwrap();
            collector.collect(&mut store, &file, NOW).unwrap();
        }
        let (names, matched_ids, project_keys) =
            codex_labels_matching(root, platform, None, NOW, "");
        let labels = SessionLabels {
            names,
            matched_ids,
            project_keys,
            ..Default::default()
        };
        let mut query = Query {
            labels: Some(&labels),
            dimension: Dimension::Project,
            ..Query::all(NOW)
        };
        let all = store.analyze(&query).unwrap();
        assert_eq!(all.usage.total(), 2400);
        assert_eq!(all.groups.len(), 2);
        let group = all
            .groups
            .iter()
            .find(|g| g.label == "Synthetic Project")
            .unwrap();
        assert!(group.key.starts_with("index-"));
        query.project_id = Some(&group.key);
        assert_eq!(store.analyze(&query).unwrap().usage.total(), 1200);
        query.project_id = None;
        for search in ["CHOSEN TITLE", "synthetic project"] {
            query.search = search;
            let result = store.analyze(&query).unwrap();
            assert_eq!(result.usage.total(), 1200);
            assert_eq!(result.groups[0].key, group.key);
        }
    }
}
