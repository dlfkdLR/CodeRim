use coderim_domain::periods::{Bounds, WeekStart};
use coderim_migration::{ACTIVE, Error, Input, prepare};
use jiff::tz::TimeZone;
use rusqlite::Connection;
use std::{fs, path::Path};

fn bounds() -> Bounds {
    Bounds::at(1_768_478_400_000, TimeZone::UTC, WeekStart::Monday).unwrap()
}

fn legacy(dir: &Path, wal: bool) -> Connection {
    let db = Connection::open(dir.join("usage.sqlite")).unwrap();
    db.execute_batch(include_str!("../../../compat/baseline/windows/usage.sql"))
        .unwrap();
    let mode = if wal { "WAL" } else { "DELETE" };
    let actual: String = db
        .query_row(&format!("PRAGMA journal_mode={mode}"), [], |row| row.get(0))
        .unwrap();
    assert_eq!(actual, mode.to_lowercase());
    db
}

#[test]
fn pending_writers_cannot_cross_the_activation_boundary() {
    for wal in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let writer = legacy(dir.path(), wal);
        let db = dir.path().join("usage.sqlite");
        let before = fs::read(&db).unwrap();
        let inputs = Input::from_directory(dir.path()).unwrap();
        let preview = dir.path().join("preview");
        for edit in [false, true] {
            let candidate = prepare(&inputs, &preview, bounds()).unwrap();
            writer.execute_batch("BEGIN IMMEDIATE").unwrap();
            if edit {
                writer.execute_batch("DELETE FROM events").unwrap();
            }
            assert!(
                matches!(candidate.activate(), Err(Error::Busy)),
                "WAL {wal} edited {edit}"
            );
            assert!(!preview.join(ACTIVE).exists());
            assert!(!writer.is_autocommit());
            writer.execute_batch("ROLLBACK").unwrap();
        }
        prepare(&inputs, &preview, bounds())
            .unwrap()
            .activate()
            .unwrap();
        assert!(preview.join(ACTIVE).exists());
        assert_eq!(fs::read(db).unwrap(), before);
        writer.execute_batch("BEGIN IMMEDIATE; ROLLBACK;").unwrap();
    }
}

#[test]
fn a_committed_change_aborts_instead_of_activating_the_old_wal_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let writer = legacy(dir.path(), true);
    let inputs = Input::from_directory(dir.path()).unwrap();
    let preview = dir.path().join("preview");
    let reviewed = prepare(&inputs, &preview, bounds()).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; DELETE FROM events; COMMIT;")
        .unwrap();
    assert!(matches!(reviewed.activate(), Err(Error::Changed)));
    assert!(!preview.join(ACTIVE).exists());
    assert_eq!(
        writer
            .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}
