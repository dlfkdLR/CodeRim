use coderim_contracts::{Profile, State};
use coderim_providers::{Failure, Request, fetch};
use serde_json::json;
use std::{fs, sync::atomic::Ordering};

#[test]
fn unknown_accounts_wait_and_data_is_bound_to_the_selected_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let profile_path = tmp.path().join("profile.json");
    let update = |account: &str| {
        fs::write(
            &profile_path,
            json!({"oauthAccount":{"accountUuid":account,"organizationUuid":"fixture-org"}})
                .to_string(),
        )
        .unwrap()
    };
    use sha2::{Digest, Sha256};
    let a = format!("{:X}", Sha256::digest(b"11:fixture-orgfixture-A"));
    for profile in [Profile::Windows, Profile::Mac] {
        let mut req = Request::new("claude", profile, tmp.path());
        req.config.insert(
            "claude_profile".into(),
            profile_path.to_str().unwrap().into(),
        );
        assert_eq!(fetch(&req), Err(Failure::Waiting));
        let now = jiff::Timestamp::now();
        let (path, body) = match profile {
            Profile::Mac => (
                "Claude/ClaudeLimits.json",
                json!({"accountScope":a,"fetchedAt":now.as_second(),"fiveHour":{"usedPercentage":50},"sevenDay":{"usedPercentage":90}}),
            ),
            Profile::Windows => (
                "claude-limits.json",
                json!({"accountScope":a,"updatedAt":now,"rate_limits":{"five_hour":{"used_percentage":50},"seven_day":{"used_percentage":90}}}),
            ),
        };
        let file = tmp.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, body.to_string()).unwrap();
        update("fixture-A");
        let row = fetch(&req).unwrap();
        assert_eq!(row.headline(profile).unwrap().used_percent, Some(90.));
        assert_eq!(row.headline(profile).unwrap().duration_minutes, 10080);
        assert_eq!(row.limits.state, State::Ready);
        update("fixture-B");
        assert_eq!(fetch(&req), Err(Failure::Waiting));
        update("fixture-A");
        let empty = match profile {
            Profile::Mac => json!({"accountScope":a,"fetchedAt":now.as_second()}),
            Profile::Windows => json!({"accountScope":a,"updatedAt":now,"rate_limits":{}}),
        };
        fs::write(&file, empty.to_string()).unwrap();
        assert_eq!(fetch(&req), Err(Failure::Waiting));
        let ambiguous = body
            .to_string()
            .replacen('{', r#"{"accountScope":"other","#, 1);
        fs::write(&file, ambiguous).unwrap();
        assert_eq!(fetch(&req), Err(Failure::Invalid));
        let mut stale = body;
        if profile == Profile::Mac {
            stale["fetchedAt"] = json!(1_600_000_000);
        } else {
            stale["updatedAt"] = json!("2020-01-01T00:00:00Z");
        }
        fs::write(&file, stale.to_string()).unwrap();
        assert_eq!(fetch(&req).unwrap().limits.state, State::Stale);
        fs::write(&file, "{").unwrap();
        assert_eq!(fetch(&req), Err(Failure::Invalid));
        req.cancelled.store(true, Ordering::Release);
        assert_eq!(fetch(&req), Err(Failure::Cancelled));
    }
}

#[test]
fn missing_codex_and_cancelled_request_do_not_touch_the_real_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let mut req = Request::new("codex", Profile::native(), tmp.path());
    req.config.insert(
        "codex_path".into(),
        tmp.path().join("missing").to_string_lossy().into_owned(),
    );
    assert_eq!(fetch(&req), Err(Failure::NeedsAuth));
    req.cancelled.store(true, Ordering::Release);
    assert_eq!(fetch(&req), Err(Failure::Cancelled));
}

#[test]
fn local_ide_quota_preserves_measurement_time_and_rejects_external_entities() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("AIAssistantQuotaManager2.xml");
    let xml = include_str!("fixtures/jetbrains.xml");
    for profile in [Profile::Mac, Profile::Windows] {
        let mut req = Request::new("jetbrains", profile, temp.path());
        req.config
            .insert("quota_file".into(), file.to_string_lossy().into_owned());
        fs::write(&file, xml).unwrap();
        let row = fetch(&req).unwrap();
        assert_eq!(row.limits.windows[0].used_percent, Some(25.));
        assert_eq!(row.limits.windows[0].unit.as_deref(), Some("credits"));
        assert_eq!(
            row.limits.windows[0].resets_at.unwrap().as_second(),
            1900000000
        );
        fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert_eq!(fetch(&req).unwrap().limits.state, State::Stale);
        fs::write(
            &file,
            format!("<!DOCTYPE application [<!ENTITY x 'disallowed'>]>{xml}"),
        )
        .unwrap();
        assert_eq!(fetch(&req), Err(Failure::Invalid));
        fs::write(&file, "<application/>").unwrap();
        assert_eq!(fetch(&req), Err(Failure::Unavailable));
        let duplicate = xml.replace(
            "&quot;current&quot;",
            "&quot;current&quot;:0,&quot;current&quot;",
        );
        fs::write(&file, duplicate).unwrap();
        assert_eq!(fetch(&req), Err(Failure::Invalid));
        let replacement = temp
            .path()
            .join(format!("{profile:?}/AIAssistantQuotaManager2.xml"));
        req.config.insert(
            "quota_file".into(),
            replacement.to_string_lossy().into_owned(),
        );
        assert_eq!(fetch(&req), Err(Failure::Unavailable));
        fs::create_dir_all(replacement.parent().unwrap()).unwrap();
        fs::write(replacement, xml.replace("&quot;3&quot;", "&quot;6&quot;")).unwrap();
        assert_eq!(
            fetch(&req).unwrap().limits.windows[0].used_percent,
            Some(50.)
        );
        req.cancelled.store(true, Ordering::Release);
        assert_eq!(fetch(&req), Err(Failure::Cancelled));
    }
}
