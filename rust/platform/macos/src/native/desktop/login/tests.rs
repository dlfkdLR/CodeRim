use super::*;
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink},
};
use tempfile::{TempDir, tempdir};

fn document(name: &str, generation: u32) -> Vec<u8> {
    let claims = serde_json::json!({"sub":"person","email":"test@example.invalid",
        "https://api.openai.com/auth":{"chatgpt_account_id": name}});
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    serde_json::to_vec(&serde_json::json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
        "tokens": {"id_token":format!("header.{payload}.test"),"account_id":name,
        "access_token":"sample", "refresh_token":"example"}, "generation":generation
    }))
    .unwrap()
}

fn write(home: &Path, name: &str, generation: u32) {
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(home.join("auth.json"))
        .unwrap();
    file.write_all(&document(name, generation)).unwrap();
}

fn fixture() -> (TempDir, TempDir, TempDir) {
    let (a, b, backup) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
    write(a.path(), "A", 1);
    write(b.path(), "B", 2);
    (a, b, backup)
}

fn plan<'a>(current: &'a Path, target: &'a Path, backup: &'a Path) -> Switch<'a> {
    Switch {
        current,
        previous: identity(current).unwrap().map(|a| a.id),
        target,
        selected: identity(target).unwrap().unwrap().id,
        backup: Some(backup),
    }
}

#[test]
fn round_trip_keeps_latest_rotation_and_does_not_move_other_data() {
    let (current, b, a) = fixture();
    let (current, b, a) = (current.path(), b.path(), a.path());
    fs::write(current.join("config.toml"), "keep").unwrap();
    let to_b = plan(current, b, a);
    write(current, "A", 3);
    to_b.commit(
        || true,
        || fs::read(a.join("auth.json")).unwrap() == document("A", 3),
    )
    .unwrap();
    assert_eq!(
        fs::read(current.join("auth.json")).unwrap(),
        document("B", 2)
    );
    write(current, "B", 4);
    plan(current, a, b).commit(|| true, || true).unwrap();
    assert_eq!(
        fs::read(current.join("auth.json")).unwrap(),
        document("A", 3)
    );
    assert_eq!(fs::read(b.join("auth.json")).unwrap(), document("B", 4));
    assert_eq!(
        fs::read_to_string(current.join("config.toml")).unwrap(),
        "keep"
    );
    for dir in [current, b, a] {
        assert_eq!(
            fs::metadata(dir.join("auth.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn no_login_can_be_replaced_without_creating_a_phantom_account() {
    let (current, b, a) = fixture();
    fs::remove_file(current.path().join("auth.json")).unwrap();
    let p = plan(current.path(), b.path(), a.path());
    p.commit(|| true, || panic!("no backup")).unwrap();
    assert_eq!(identity(current.path()).unwrap().unwrap().id, p.selected);
    assert!(identity(a.path()).unwrap().is_none());
}

#[test]
fn reference_failure_cancellation_or_changed_profile_keeps_current_login() {
    let (current, b, a) = fixture();
    let (current, b, a) = (current.path(), b.path(), a.path());
    let p = plan(current, b, a);
    assert_eq!(p.commit(|| true, || false), Err(Error::Backup));
    assert_eq!(p.commit(|| false, || true), Err(Error::Changed));
    assert_eq!(
        p.commit(
            || true,
            || {
                write(b, "C", 5);
                true
            }
        ),
        Err(Error::Changed)
    );
    assert_eq!(p.commit(|| true, || true), Err(Error::Changed));
    write(b, "B", 3);
    write(a, "C", 5);
    assert_eq!(p.commit(|| true, || true), Err(Error::Changed));
    assert_eq!(fs::read(a.join("auth.json")).unwrap(), document("C", 5));
    assert_eq!(
        fs::read(current.join("auth.json")).unwrap(),
        document("A", 1)
    );
    assert_eq!(fs::read_dir(current).unwrap().count(), 1);
}

#[test]
fn detects_real_open_files_and_competing_switches() {
    let (current, b, a) = fixture();
    let home = Home::open(current.path()).unwrap();
    let reader = fs::File::open(current.path().join("auth.json")).unwrap();
    assert!(home.held().unwrap());
    drop(reader);
    assert!(!home.held().unwrap());
    home.lock().unwrap();
    assert_eq!(
        plan(current.path(), b.path(), a.path()).commit(|| true, || true),
        Err(Error::Busy)
    );
}

#[test]
fn rejects_links_shared_permissions_unrelated_logins_and_mismatched_claims() {
    let (current, b, a) = fixture();
    let file = current.path().join("auth.json");
    let alias = a.path().join("alias");
    symlink(current.path(), &alias).unwrap();
    assert!(matches!(identity(&alias), Err(Error::Unsafe)));
    fs::hard_link(&file, a.path().join("copy")).unwrap();
    assert!(matches!(identity(current.path()), Err(Error::Unsafe)));
    fs::remove_file(a.path().join("copy")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(identity(current.path()), Err(Error::Unsafe)));
    fs::remove_file(&file).unwrap();
    symlink(b.path().join("auth.json"), &file).unwrap();
    assert!(matches!(identity(current.path()), Err(Error::Unsafe)));
    let mut input: serde_json::Value = serde_json::from_slice(&document("A", 1)).unwrap();
    for (field, value) in [
        ("/tokens/account_id", "B"),
        ("/OPENAI_API_KEY", "test"),
        ("/auth_mode", "apikey"),
        ("/tokens/refresh_token", ""),
    ] {
        let old = input.pointer_mut(field).unwrap().take();
        *input.pointer_mut(field).unwrap() = serde_json::json!(value);
        assert!(matches!(
            parse(&serde_json::to_vec(&input).unwrap()),
            Err(Error::Invalid)
        ));
        *input.pointer_mut(field).unwrap() = old;
    }
}
