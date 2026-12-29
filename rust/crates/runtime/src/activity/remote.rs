//! Remote catalog entries carry no event stream. Never feed these rows to Tracker.
use super::{
    catalog::{label, project_from_cwd, text},
    open_database,
};
use coderim_ingest::{Platform, Source, session_key};
use std::{fmt, path::Path};

const SIX_HOURS: i64 = 21_600_000;

#[derive(Clone)]
pub struct RemoteTask {
    pub key: String,
    pub title: String,
    pub project: Option<String>,
    pub kind: &'static str,
    thread: String,
    at: i64,
}

impl fmt::Debug for RemoteTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RemoteTask([redacted])")
    }
}

impl RemoteTask {
    pub fn recent(&self, now: i64) -> bool {
        (now.saturating_sub(SIX_HOURS)..=now).contains(&self.at)
    }
    pub fn url(&self) -> String {
        format!("codex://threads/{}", self.thread)
    }
}

pub(super) fn read(
    root: &Path,
    cutoff: Option<i64>,
    now: i64,
) -> rusqlite::Result<Vec<RemoteTask>> {
    let db = open_database(&root.join("sqlite/codex-dev.db"))?;
    let mut statement = db.prepare(
        "SELECT substr(CAST(c.host_id AS BLOB),1,257),substr(CAST(c.thread_id AS BLOB),1,37),
                substr(CAST(c.display_title AS BLOB),1,641),substr(CAST(c.cwd AS BLOB),1,4097),
                CAST(c.source_updated_at*1000 AS INTEGER),h.host_kind
         FROM local_thread_catalog c JOIN local_thread_catalog_hosts h ON h.host_id=c.host_id
         WHERE h.host_kind IN ('remote-control','ssh','wsl') AND c.missing_candidate=0
           AND c.source_kind!='subagent' AND c.host_id!='local'
           AND c.source_updated_at BETWEEN ?1 AND ?2
         ORDER BY c.source_updated_at DESC, c.host_id, c.thread_id LIMIT 32",
    )?;
    let earliest = now
        .saturating_sub(SIX_HOURS)
        .max(cutoff.map_or(0, |t| t.saturating_add(1)));
    let mut rows = statement.query([earliest as f64 / 1000., now as f64 / 1000.])?;
    let mut tasks = Vec::<RemoteTask>::new();
    while let Some(row) = rows.next()? {
        let Some(host) = text(row, 0)
            .filter(|v| !v.is_empty() && v.len() <= 256 && !v.contains(char::is_control))
        else {
            continue;
        };
        let Some(id) = text(row, 1).filter(|v| {
            v.len() == 36
                && v.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        }) else {
            continue;
        };
        let at = row.get(4)?;
        if !(earliest..=now).contains(&at) {
            continue;
        }
        let key = session_key(
            Source::Codex,
            &format!("remote\0{host}\0{id}"),
            Platform::Mac,
        );
        if tasks.iter().any(|t| t.key == key) {
            continue;
        }
        let kind = match row.get::<_, String>(5)?.as_str() {
            "ssh" => "SSH",
            "wsl" => "WSL",
            _ => "Remote",
        };
        let title = text(row, 2)
            .and_then(label)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Task {}", &id[..8]));
        let project = text(row, 3)
            .filter(|v| v.len() <= 4096)
            .and_then(|cwd| label(project_from_cwd(cwd, "")))
            .map(str::to_owned);
        tasks.push(RemoteTask {
            key,
            thread: id.into(),
            title,
            kind,
            project,
            at,
        });
        if tasks.len() == 6 {
            break;
        }
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_tasks_are_recent_bounded_and_separate_from_runtime_events() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        assert!(read(root, None, 30_000_000).is_err());
        std::fs::create_dir(root.join("sqlite")).unwrap();
        let db = rusqlite::Connection::open(root.join("sqlite/codex-dev.db")).unwrap();
        db.execute_batch("CREATE TABLE local_thread_catalog_hosts(host_id TEXT,host_kind TEXT);
          INSERT INTO local_thread_catalog_hosts VALUES ('h','ssh'),('w','wsl'),('local','ssh'),('x','other');
          CREATE TABLE local_thread_catalog(host_id TEXT,thread_id TEXT,display_title TEXT,cwd TEXT,source_updated_at REAL,missing_candidate INT,source_kind TEXT);").unwrap();
        let insert = |host: &str, seq: i32, time: i64, missing: i64, source: &str| {
            let id = format!("a1234567-0000-1111-2222-{seq:012}");
            db.execute("INSERT INTO local_thread_catalog VALUES (?1,?2,'Private task','C:\\work\\project',?3,?4,?5)",rusqlite::params![host,id,time,missing,source]).unwrap();
        };
        for (i, t) in [1, 8400, 29990, 30000, 30001].into_iter().enumerate() {
            insert("w", i as i32, t, 0, "main");
        }
        for (host, missing, source) in [
            ("h", 0, "subagent"),
            ("local", 0, "main"),
            ("x", 0, "main"),
            ("h", 1, "main"),
        ] {
            insert(host, 42, 29999, missing, source);
        }
        db.execute_batch(
            "INSERT INTO local_thread_catalog VALUES('w','bad','No match','',29999,0,'main')",
        )
        .unwrap();
        let tasks = read(root, None, 30_000_000).unwrap();
        assert_eq!(tasks.len(), 3);
        assert_eq!(tasks[0].kind, "WSL");
        assert_eq!(tasks[0].project.as_deref(), Some("project"));
        assert_eq!(
            tasks[0].url(),
            "codex://threads/a1234567-0000-1111-2222-000000000003"
        );
        assert!(!format!("{tasks:?}").contains("Private"));
        assert_eq!(read(root, Some(29_990_000), 30_000_000).unwrap().len(), 1);
        for i in 5..20 {
            insert("h", i, 29999, 0, "main");
        }
        let tasks = read(root, None, 30_000_000).unwrap();
        assert_eq!(tasks.len(), 6);
        assert_eq!(tasks[1].kind, "SSH");
        assert!(!tasks[0].recent(60_000_000));
    }
}
