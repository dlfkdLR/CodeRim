use super::*;
use coderim_presentation::usage::{Item, Rank, UsagePage};

fn press(app: &mut App, command: &str) {
    let key = command.replace("{generation}", &app.usage.generation.to_string());
    let action = Action::Command(format!("usage/{key}"));
    assert!(
        app.render().usage.unwrap().contains(&action),
        "Missing {key}"
    );
    app.dispatch(action).unwrap();
    pump(app);
}

fn expanded(page: &UsagePage) -> Vec<&Rank> {
    page.sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Ranking(rows) => Some(rows.iter()),
            _ => None,
        })
        .flatten()
        .filter(|row| row.expanded == Some(true))
        .collect()
}

fn assert_pair(app: &App) {
    let page = app.render().usage.unwrap();
    let rows = expanded(&page);
    assert_eq!(rows.len(), 2);
    let mut ids = Vec::new();
    for (row, count) in rows.iter().zip(["0", "1"]) {
        let id = row
            .detail
            .iter()
            .find_map(|item| match item {
                Item::Identifier(value) => Some(value),
                _ => None,
            })
            .unwrap();
        assert!(!id.is_empty());
        ids.push(id);
        for label in ["Started", "Last active", "Images in interval"] {
            let detail = row
                .detail
                .iter()
                .find_map(|item| match item {
                    Item::Row(field) if field.title == label => Some(&field.detail),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {label}"));
            assert!(!detail.is_empty() && detail != "—");
            if label == "Images in interval" {
                assert_eq!(detail, count);
            }
        }
    }
    assert_ne!(ids[0], ids[1]);
}

#[test]
fn mac_sessions_follow_three_levels_both_ways_and_restore_two_expanded_rows() {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir, Profile::Mac);
    let folder = paths.codex.join("sessions");
    fs::create_dir_all(&folder).unwrap();
    let at = Timestamp::now();
    for (id, parent, n) in [
        ("root", None, 1200),
        ("child", Some("root"), 500),
        ("leaf", Some("child"), 200),
    ] {
        let mut meta = json!({"type":"session_meta","timestamp":at.to_string(),"payload":{"id":id,"model":"gpt-5.5"}});
        if let Some(parent) = parent {
            meta["payload"]["parent_thread_id"] = parent.into();
            meta["payload"]["subagent_history_start_ordinal"] = 1.into();
        }
        let mut event =
            serde_json::from_str::<serde_json::Value>(&counter(at, n, Some(n))).unwrap();
        event["ordinal"] = 2.into();
        let mut log = format!("{meta}\n{event}\n");
        if id == "child" {
            let image = json!({"type":"response_item","ordinal":3,"timestamp":at.to_string(),"payload":{"type":"message","role":"user","content":[{"type":"input_image","image_url":"data:image/png;base64,AA=="}]}});
            log.push_str(&format!("{image}\n"));
        }
        fs::write(folder.join(format!("{id}.jsonl")), log).unwrap();
    }
    let mut app = open_usage(paths);
    app.prefs.show_agents = true;
    app.prefs.show_images = true;
    app.prefs.show_time = true;
    check_selection(&app, 1900);
    press(&mut app, "expand/session/0/{generation}");
    press(&mut app, "expand/session/1/{generation}");
    assert_pair(&app);
    for (start, link, expected, blocked) in [
        (
            0,
            "child/session/0/{generation}/0",
            [1200, 500, 200],
            "parent/session/0",
        ),
        (
            2,
            "parent/session/0/{generation}",
            [200, 500, 1200],
            "child/session/0",
        ),
    ] {
        if start == 2 {
            press(&mut app, "expand/session/2/{generation}");
        }
        press(&mut app, &format!("pick/session/{start}/{{generation}}"));
        check_selection(&app, expected[0]);
        press(&mut app, link);
        check_selection(&app, expected[1]);
        let reverse = format!(
            "usage/{blocked}/{}{}",
            app.usage.generation,
            if start == 0 { "" } else { "/0" }
        );
        assert!(
            !app.render()
                .usage
                .unwrap()
                .contains(&Action::Command(reverse.clone()))
        );
        command(&mut app, &reverse);
        pump(&mut app);
        check_selection(&app, expected[1]);
        press(&mut app, link);
        check_selection(&app, expected[2]);
        for n in [expected[1], expected[0], 1900] {
            press(&mut app, "back");
            check_selection(&app, n);
        }
        if start == 2 {
            press(&mut app, "expand/session/2/{generation}");
        }
        assert_pair(&app);
    }
    assert!(app.stop());
}
