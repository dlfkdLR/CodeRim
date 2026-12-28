//! Last-boundary failures must leave readers, owner and deletion cutoff in
//! agreement. Mutate only the synthetic source, at a deterministic savepoint.
use coderim_ingest::{Platform, Source};
use coderim_storage::{Collector, Error, Progress, Query, Store};
use serde_json::json;
use std::fs;
const NOW: i64 = 1_768_478_400_000;

fn log(provider: Source, amount: i64) -> String {
    let at = "2026-01-15T11:30:00Z";
    let usage = json!({"input_tokens":amount,"cached_input_tokens":0,"output_tokens":0});
    if provider == Source::Codex {
        let header = json!({"type":"session_meta","payload":{"id":"job","model":"gpt-5.5"}});
        let body = json!({"type":"event_msg","timestamp":at,"payload":{"type":"token_count","info":{"last_token_usage":usage,"total_token_usage":usage}}});
        format!("{header}\n{body}\n")
    } else {
        let body = json!({"type":"assistant","timestamp":at,"sessionId":"job","message":{"id":"turn","role":"assistant","model":"claude-sonnet-4-6","usage":usage}});
        format!("{body}\n")
    }
}

#[test]
fn cancellation_and_a_late_write_keep_the_committed_totals_and_deletion_boundary() {
    for source in [Source::Codex, Source::Claude] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("job.jsonl");
        let database = dir.path().join("history.sqlite");
        let mut store = Store::open(&database, source).unwrap();
        let cutoff = NOW - 86_400_000;
        store.clear(cutoff).unwrap();
        let mut scan = Collector::new(b"fixture");
        scan.platform = Platform::Mac;
        fs::write(&path, log(source, 1200)).unwrap();
        scan.collect(&mut store, &path, NOW).unwrap();
        let before = store.version().unwrap();
        let read = |view: &Store| view.analyze(&Query::all(NOW)).unwrap().usage.total();
        let reader = Store::read_only(&database, source).unwrap();
        assert_eq!(read(&reader), 1200);
        for cancel in [true, false] {
            fs::write(&path, log(source, 700)).unwrap();
            let result = scan.rebuild_with(&mut store, std::slice::from_ref(&path), NOW, |step| {
                if step == Progress::Staged {
                    assert_eq!(read(&reader), 1200);
                    if cancel {
                        return Err(Error::Cancelled);
                    }
                    fs::write(&path, log(source, 12345)).unwrap();
                }
                Ok(())
            });
            assert!(matches!(
                (cancel, result),
                (true, Err(Error::Cancelled)) | (false, Err(Error::SourceChanged))
            ));
            assert_eq!(store.version().unwrap(), before);
            assert_eq!(read(&reader), 1200);
            assert_eq!(read(&store), 1200);
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                log(source, if cancel { 700 } else { 12345 })
            );
        }
        fs::write(&path, log(source, 700)).unwrap();
        scan.rebuild_with(&mut store, std::slice::from_ref(&path), NOW, |_| Ok(()))
            .unwrap();
        assert_eq!(read(&reader), 700);
        assert_eq!(store.version().unwrap().cutoff_ms, Some(cutoff));
        assert_eq!(fs::read_to_string(&path).unwrap(), log(source, 700));
    }
}
