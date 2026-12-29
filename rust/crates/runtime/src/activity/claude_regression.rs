//! Synthetic macOS recheck inputs. A registration only ever points to this
//! test process. No tool configuration, live transcript or network is used.
use super::*;
use serde_json::json;

fn probe(status: Option<&str>, records: &[Value]) -> Session {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir_all(root.join("sessions")).unwrap();
    fs::create_dir_all(root.join("projects/-fixture")).unwrap();
    let now = 2_000_000_000_000i64;
    let metadata = json!({"pid":std::process::id(),"sessionId":"id-test","cwd":"/fixture","name":"qa-3d","status":status,"statusUpdatedAt":now - 3_000});
    fs::write(root.join("sessions/fixture.json"), metadata.to_string()).unwrap();
    let mut data = String::new();
    for record in records {
        data.push_str(&record.to_string());
        data.push('\n');
    }
    fs::write(root.join("projects/-fixture/id-test.jsonl"), data).unwrap();
    let mut rows = claude(root, Platform::Mac, now);
    assert_eq!(rows.len(), 1);
    rows.remove(0)
}

#[test]
fn port_claude_six_registrations_and_title() {
    let mut phases = Vec::new();
    let mut titles = Vec::new();
    for status in [Some("busy"), Some("waiting"), None] {
        for offset in [400, 9000] {
            let at = 2_000_000_000_000i64 - offset;
            let row = probe(
                status,
                &[
                    json!({"type":"system","subtype":"turn_duration","timestamp":at}),
                    json!({"type":"custom-title","customTitle":"Project review"}),
                ],
            );
            phases.push(row.phase);
            titles.push(row.title);
        }
    }
    eprintln!("registration phases {phases:?}, titles {titles:?}");
    use Phase::{Done, Running, Waiting};
    assert_eq!(phases, [Done, Running, Done, Waiting, Done, Done]);
    assert_eq!(titles, ["Project review"; 6]);
}

#[test]
fn port_claude_five_interruption_forms() {
    let interrupt = "[Request interrupted by user]";
    let cases = [
        json!("work"),
        json!(interrupt),
        json!([{"type":"text", "text":interrupt}]),
        json!([{"type":"text","text":"more"}, {"type":"text", "text":interrupt}]),
        json!("[Request interrupted for maintenance]"),
    ];
    let phases = cases.map(|content| {
        probe(None, &[json!({"type":"user","timestamp":1_999_999_999_600i64,"message":{"content":content}})]).phase
    });
    use Phase::{Running, Stopped};
    assert_eq!(phases, [Running, Stopped, Stopped, Stopped, Running]);
}
