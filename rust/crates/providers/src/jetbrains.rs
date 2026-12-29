//! JetBrains exposes a persisted quota snapshot in IDE options. Read only
//! that option and preserve the mtime as the measurement clock.
use crate::{Failure, Request, value::*};
use coderim_contracts::{Error, Profile, Provider, State, Window, read_bounded};
use jiff::Timestamp;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

pub(super) fn fetch(request: &Request) -> Result<Provider, Failure> {
    let now = Timestamp::now();
    if let Some(path) = request.setting("quota_file") {
        let file = Path::new(path);
        if !file.is_absolute() || !file.ends_with("AIAssistantQuotaManager2.xml") {
            return Err(Failure::Invalid);
        }
        return read(request, file, now);
    }
    let root = match request.profile {
        Profile::Mac => env::var_os("HOME")
            .map(|p| PathBuf::from(p).join("Library/Application Support/JetBrains")),
        Profile::Windows => env::var_os("APPDATA").map(|p| PathBuf::from(p).join("JetBrains")),
    }
    .filter(|p| p.is_absolute())
    .ok_or(Failure::NeedsAuth)?;
    discover(request, &root, now)
}

fn discover(request: &Request, root: &Path, now: Timestamp) -> Result<Provider, Failure> {
    let dirs = fs::read_dir(root).map_err(|_| Failure::NeedsAuth)?;
    let mut candidates = Vec::new();
    for dir in dirs.take(256).flatten() {
        if !dir.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = dir.path().join("options/AIAssistantQuotaManager2.xml");
        if let Ok(mtime) = fs::symlink_metadata(&path).and_then(|m| m.modified()) {
            candidates.push((mtime, path));
        }
    }
    candidates.sort_unstable_by(|a, b| b.cmp(a));
    let mut reason = Failure::Unavailable;
    for (_, path) in candidates {
        request.check()?;
        match read(request, &path, now) {
            Ok(row) => return Ok(row),
            Err(e) => reason = e,
        }
    }
    Err(reason)
}

fn read(req: &Request, path: &Path, now: Timestamp) -> Result<Provider, Failure> {
    let stamp = || {
        fs::symlink_metadata(path)
            .and_then(|m| m.modified())
            .map_err(|_| Failure::Unavailable)
    };
    let before = stamp()?;
    let bytes = read_bounded(path, 1_048_576).map_err(|e| {
        if e == Error::Invalid {
            Failure::Invalid
        } else {
            Failure::Unavailable
        }
    })?;
    if stamp()? != before {
        return Err(Failure::Unavailable);
    }
    let at = Timestamp::try_from(before).map_err(|_| Failure::Invalid)?;
    let xml = std::str::from_utf8(&bytes).map_err(|_| Failure::Invalid)?;
    let doc = roxmltree::Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 8192,
            ..Default::default()
        },
    )
    .map_err(|_| Failure::Invalid)?;
    let component = doc
        .descendants()
        .find(|x| {
            x.has_tag_name("component") && x.attribute("name") == Some("AIAssistantQuotaManager2")
        })
        .ok_or(Failure::Unavailable)?;
    let option = |name: &str| {
        component
            .children()
            .find(|x| x.has_tag_name("option") && x.attribute("name") == Some(name))
            .and_then(|x| x.attribute("value"))
    };
    let quota = crate::wire::parse(option("quotaInfo").ok_or(Failure::Unavailable)?.as_bytes())?;
    let current = positive(&quota["current"]).ok_or(Failure::Invalid)?;
    let maximum = positive(&quota["maximum"])
        .filter(|n| *n > 0.)
        .ok_or(Failure::Unavailable)?;
    let reset = option("nextRefill")
        .and_then(|v| crate::wire::parse(v.as_bytes()).ok())
        .and_then(|v| date(&v["next"]));
    let mut rows = Rows {
        plan: text(&quota["type"]).map(str::to_owned),
        ..Default::default()
    };
    rows.add(Window {
        id: "quota".into(),
        name: "AI Assistant credits".into(),
        used_percent: ratio(Some(current), Some(maximum)),
        unit: Some("credits".into()),
        display_value: Some(format!("{current:.2} / {maximum:.2} credits")),
        resets_at: reset,
        ..Default::default()
    });
    let mut row = rows.finish(req, at)?;
    if !(-60..=300).contains(&(now.as_second() - at.as_second())) || reset.is_some_and(|r| r <= now)
    {
        row.limits.state = State::Stale;
    }
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn automatic_selection_and_explicit_ide_use_recorded_time() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let req = Request::new("jetbrains", Profile::Mac, root);
        let now = Timestamp::from_second(1_768_478_400).unwrap();
        let stamp = |path: &Path, offset: i64| {
            fs::OpenOptions::new()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(UNIX_EPOCH + Duration::from_secs((now.as_second() + offset) as u64))
                .unwrap();
        };
        let save = |ide: &str, s: &str, offset: i64| {
            let file = root.join(ide).join("options/AIAssistantQuotaManager2.xml");
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, s).unwrap();
            stamp(&file, offset);
            file
        };
        let xml = include_str!("../tests/fixtures/jetbrains.xml");
        let older = save("IDE-A", xml, -90);
        let newer = save("IDE-B", &xml.replace("&quot;3&quot;", "&quot;6&quot;"), -10);
        save("IDE-C", "<truncated", -5);
        let auto = discover(&req, root, now).unwrap();
        assert_eq!(auto.limits.windows[0].used_percent, Some(50.));
        assert_eq!(
            auto.limits.updated_at.unwrap().as_second(),
            now.as_second() - 10
        );
        assert_eq!(
            read(&req, &older, now).unwrap().limits.windows[0].used_percent,
            Some(25.)
        );
        for (offset, state) in [
            (-301, State::Stale),
            (-300, State::Ready),
            (60, State::Ready),
            (61, State::Stale),
        ] {
            stamp(&newer, offset);
            assert_eq!(read(&req, &newer, now).unwrap().limits.state, state);
        }
        let expired = save("IDE-D", &xml.replace("1900000000000", "1768478400000"), 0);
        assert_eq!(
            read(&req, &expired, now).unwrap().limits.state,
            State::Stale
        );
    }
}
