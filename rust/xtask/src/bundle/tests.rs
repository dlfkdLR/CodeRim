use super::*;

#[test]
fn canonical_snapshot_matches_independent_python_digest_and_rejects_duplicate_keys() {
    let data = json!({"version":"2.1.41-rust.1","gitHead":"a".repeat(40),"format":1,
        "inputs":{"rust/가🦀.rs":"b".repeat(64),"rust/Cargo.toml":"c".repeat(64)}});
    assert_eq!(
        sha(strict::canonical(&data).as_bytes()),
        "1105b035d30a2168f7a29a0b3bf14f4ca030ff797858eddf0efe61aca2cc71f4"
    );
    assert!(strict::parse(br#"{"products":{"relay":{"version":"1","version":"2"}}}"#).is_err());
}

use crate::CATALOG;
use std::io::Write;
use tempfile::TempDir;
use zip::{System, ZipWriter, write::SimpleFileOptions};

const VERSION: &str = "2.1.41-rust.1";
const STEM: &str = "CodeRim-Preview-2.1.41-rust.1";
const HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const WASM: &[u8] = b"\0asm\x01\0\0\0\0\x01\0";
type Payload = BTreeMap<String, Vec<u8>>;

fn write(root: &Path, file: &str, data: impl AsRef<[u8]>) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn emit(dir: &Path, path: &str, value: &Value) {
    write(dir, path, serde_json::to_vec_pretty(value).unwrap());
}

fn package(dir: &Path, archive: &str, prefix: &str, files: &Payload) -> String {
    let path = dir.join(archive);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut zip = ZipWriter::new(File::create(path).unwrap());
    let mut tree = json!({});
    // On Windows the writer defaults to DOS, which loses executable bits on read.
    let options = SimpleFileOptions::default()
        .system(System::Unix)
        .unix_permissions(0o755);
    for (name, data) in files {
        zip.start_file(format!("{prefix}{name}"), options).unwrap();
        zip.write_all(data).unwrap();
        tree[name] = json!({"size":data.len(), "sha256":sha(data), "executable":true});
    }
    zip.finish().unwrap();
    sha(strict::canonical(&tree).as_bytes())
}

fn checkout(repo: &Path) -> Snapshot {
    for tree in source::TREES.iter().chain(source::RESOURCES) {
        fs::create_dir_all(repo.join(tree)).unwrap();
    }
    for name in source::STATIC.iter().copied().chain([
        CATALOG,
        "rust/apps/desktop/src/main.rs",
        "rust/apps/relay/wrangler.toml",
        "rust/xtask/src/검사.rs",
    ]) {
        write(repo, name, name);
    }
    write(
        repo,
        "rust/Cargo.toml",
        format!("version = \"{VERSION}\"\n"),
    );
    for name in [
        "alarms", "apns", "bridge", "http", "module", "relay", "sql", "store", "worker",
    ] {
        write(repo, &format!("rust/apps/relay/worker/{name}.mjs"), name);
    }
    for name in source::SITE {
        write(repo, &format!("website/{name}"), name);
    }
    for name in ["preview.html", "preview-en.html"] {
        write(
            repo,
            &format!("website/{name}"),
            r#"<body class="preview">"#,
        );
    }
    let services = (0..70)
        .map(|n| json!({"id":format!("test{n}"), "paid":n<3}))
        .collect::<Vec<_>>();
    emit(
        repo,
        "website/preview-providers.json",
        &json!({"version":VERSION,"providers":services}),
    );
    Snapshot::capture(repo, HEAD.into()).unwrap()
}

fn apple(dir: &Path, source: &Snapshot, products: &mut Value) {
    let mac_zip = format!("{STEM}-macOS-universal.zip");
    let dmg = format!("{STEM}-macOS-universal.dmg");
    let mac_tree = package(
        dir,
        &format!("macOS/{mac_zip}"),
        "CodeRim Preview.app/",
        &Payload::from([
            ("Contents/Info.plist".into(), b"test".to_vec()),
            ("Contents/Helpers/coderim-preview".into(), b"test".to_vec()),
            ("Contents/MacOS/coderim-desktop".into(), b"test".to_vec()),
            (
                "Contents/Resources/providers.json".into(),
                CATALOG.as_bytes().to_vec(),
            ),
        ]),
    );
    let ios_tree = package(
        dir,
        &format!("iOS/{STEM}-iOS-arm64-unsigned.zip"),
        "CodeRimPhone.app/",
        &Payload::from([
            ("Info.plist".into(), b"test".to_vec()),
            ("CodeRimPhone".into(), b"test".to_vec()),
            (
                "PlugIns/CodeRimLive.appex/CodeRimLive".into(),
                b"test".to_vec(),
            ),
        ]),
    );
    let mut image = vec![0; 1024];
    image[512..516].copy_from_slice(b"koly");
    write(dir, &format!("macOS/{dmg}"), &image);
    write(
        dir,
        "macOS/coderim-preview.rb",
        format!("version \"{VERSION}\"\nsha256 \"{}\"\n", sha(&image)),
    );
    let mut inputs = json!({});
    for name in [
        "rust/Cargo.toml",
        "rust/Cargo.lock",
        CATALOG,
        "rust/apps/desktop/src/main.rs",
    ] {
        inputs[name] = json!(source.inputs[name]);
    }
    let digest = sha(inputs
        .to_string()
        .replace(':', ": ")
        .replace(',', ", ")
        .as_bytes());
    let arches = json!(["aarch64-apple-darwin", "x86_64-apple-darwin"]);
    emit(
        dir,
        MAC_RECORD,
        &json!({"baseCommit":HEAD,"build":"20141.1","version":VERSION,
        "architectures":arches,"inputs":inputs,"inputDigest":digest}),
    );
    products["macOS"] = json!({"version":VERSION,"architectures":arches,"build":"20141.1","inputCount":4,
        "inputDigest":digest, "buildRecord":MAC_RECORD,"appTreeDigest":mac_tree,"inputChecksums":{
            mac_zip.clone():sha(&fs::read(dir.join("macOS").join(mac_zip)).unwrap()), dmg:sha(&image)}});
    products["iOS"] = json!({"version":VERSION,"build":"20141.1","target":"aarch64-apple-ios","appTreeDigest":ios_tree});
}

fn windows(dir: &Path, products: &mut Value) {
    let mut records = json!({});
    for arch in ARCHES {
        let mut bins = json!({});
        let stem = windows_stem(VERSION, arch);
        for (kind, ext) in [("portable", "zip"), ("msix", "msix")] {
            let mut payload = Payload::new();
            for name in [
                "CodeRim.exe",
                "CodeRimCLI.exe",
                "coderim-claude-bridge.exe",
                "CodeRim.UpdateWorker.exe",
            ] {
                if kind == "msix" && name.contains("UpdateWorker") {
                    continue;
                }
                let data = format!("{arch} {name}").into_bytes();
                bins[name] = json!(sha(&data));
                payload.insert(name.into(), data);
            }
            if kind == "msix" {
                payload.insert("AppxManifest.xml".into(), b"manifest".to_vec());
            }
            let rows = payload
                .iter()
                .map(|(key, data)| json!({"path":key,"size":data.len(),"sha256":sha(data)}))
                .collect::<Vec<_>>();
            emit(
                dir,
                &format!("evidence/windows/{arch}/{kind}.inventory.json"),
                &json!({
                "schema":1, "product":"CodeRim", "architecture":arch, "version":"2.1.41", "files":rows}),
            );
            if kind == "msix" {
                payload.insert("AppxBlockMap.xml".into(), b"block-map".to_vec());
                payload.insert("[Content_Types].xml".into(), b"types".to_vec());
            }
            package(dir, &format!("windows/{arch}/{stem}.{ext}"), "", &payload);
        }
        records[arch] = json!({"architecture":arch,"version":"2.1.41","build":VERSION,
            "portableFiles":4,"msixFiles":4,"binarySHA256":bins});
    }
    products["Windows"] = json!({"version":VERSION, "architectures":records});
}

fn web(repo: &Path, dir: &Path, products: &mut Value) {
    let mut relay = Payload::from([
        (
            "wrangler.toml".into(),
            b"rust/apps/relay/wrangler.toml".to_vec(),
        ),
        ("src/relay.wasm".into(), WASM.to_owned()),
        ("THIRD-PARTY-NOTICES.txt".into(), b"test".to_vec()),
    ]);
    for name in [
        "alarms", "apns", "bridge", "http", "module", "relay", "sql", "store", "worker",
    ] {
        relay.insert(format!("src/{name}.mjs"), name.as_bytes().to_vec());
    }
    let checks = relay
        .iter()
        .map(|(key, v)| format!("{}  {key}\n", sha(v)))
        .collect::<String>();
    relay.insert("SHA256SUMS".into(), checks.into_bytes());
    package(dir, &format!("relay/{STEM}-relay-wasm.zip"), "", &relay);
    products["relay"] = json!({"version":VERSION,"checksumsVerified":12,"wasmSHA256":sha(WASM)});
    let mut site = Payload::new();
    for &name in source::SITE {
        let bytes = match name {
            "preview.html" | "preview-en.html" => {
                br#"<body class="preview" data-matcher="preview-search.wasm">"#.to_vec()
            }
            _ => fs::read(repo.join("website").join(name)).unwrap(),
        };
        site.insert(name.to_owned(), bytes);
    }
    site.insert("preview-search.wasm".into(), WASM.to_vec());
    package(dir, &format!("website/{STEM}-website.zip"), "", &site);
    products["website"] = json!({"version":VERSION,"files":site.len(),"checksumsVerified":site.len()-1,
        "wasmSHA256":sha(WASM),"providers":70,"paid":3});
}

fn seal(dir: &Path, mut manifest: Value) {
    let mut files = json!({});
    for name in paths(VERSION) {
        let data = fs::read(dir.join(&name)).unwrap();
        files[&name] = json!({"size":data.len(),"sha256":sha(&data)});
    }
    manifest["files"] = files;
    write_checksums(dir, &manifest);
}

fn write_checksums(dir: &Path, manifest: &Value) {
    emit(dir, "manifest.json", manifest);
    let mut names = paths(VERSION);
    names.insert("manifest.json".into());
    let checks = names
        .iter()
        .map(|name| format!("{}  {name}\n", sha(&fs::read(dir.join(name)).unwrap())))
        .collect::<String>();
    write(dir, "SHA256SUMS", checks);
}

struct Fixture {
    _temp: TempDir,
    repo: PathBuf,
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("checkout");
        let dir = temp.path().join("bundle");
        let source = checkout(&repo);
        emit(&dir, RECORD, &source.record());
        let mut products = json!({});
        apple(&dir, &source, &mut products);
        windows(&dir, &mut products);
        web(&repo, &dir, &mut products);
        seal(
            &dir,
            json!({"format":1,"hash":"SHA-256","product":"CodeRim Rust Preview","version":VERSION,
            "source":{"gitHead":HEAD,"inputCount":source.inputs.len(),"record":RECORD,"sourceDigest":source.digest},
            "products":products}),
        );
        Self {
            _temp: temp,
            repo,
            dir,
        }
    }

    fn manifest(&self) -> Value {
        load(&self.dir, "manifest.json").unwrap()
    }

    fn verify(&self) -> Result<()> {
        verify_at(&self.repo, &self.dir, || Ok(HEAD.into()))
    }
}

#[test]
fn complete_synthetic_five_product_collection_verifies_and_detects_source_drift() {
    let f = Fixture::new();
    f.verify().unwrap();
    for ignored in [
        "rust/compat/baseline/run.json",
        "rust/crates/x/target/traces.rs",
        "rust/apps/.local/test.rs",
    ] {
        write(&f.repo, ignored, "ignored");
    }
    f.verify().unwrap();
    assert!(verify_at(&f.repo, &f.dir, || Ok("b".repeat(40))).is_err());
    write(&f.repo, "rust/crates/new/src/lib.rs", "uncommitted");
    assert!(f.verify().unwrap_err().contains("checkout"));
    fs::remove_file(f.repo.join("rust/crates/new/src/lib.rs")).unwrap();
    write(&f.repo, "rust/xtask/src/검사.rs", "changed");
    assert!(f.verify().unwrap_err().contains("checkout"));
}

#[test]
fn changed_input_record_and_moving_head_cannot_be_hidden_by_bundle_checksums() {
    let f = Fixture::new();
    let calls = std::cell::Cell::new(0);
    let result = verify_at(&f.repo, &f.dir, || {
        let old = calls.replace(1);
        Ok(if old == 0 {
            HEAD.into()
        } else {
            "b".repeat(40)
        })
    });
    assert!(result.unwrap_err().contains("changed during"));
    let original = load(&f.dir, RECORD).unwrap();
    for key in ["sourceDigest", "gitHead", "inputs"] {
        let mut record = original.clone();
        if key == "inputs" {
            record[key]["rust/Cargo.lock"] = json!("1".repeat(64));
        } else {
            record[key] = json!("a different value");
        }
        emit(&f.dir, RECORD, &record);
        seal(&f.dir, f.manifest());
        assert!(f.verify().unwrap_err().contains("source.json"));
    }
}

#[test]
fn a_valid_outer_checksum_never_substitutes_for_matching_versions_and_inventories() {
    let f = Fixture::new();
    let original = f.manifest();
    for product in PRODUCTS {
        let mut manifest = original.clone();
        manifest["products"][product]["version"] = json!("1.0.0-rust.1");
        write_checksums(&f.dir, &manifest);
        assert!(f.verify().unwrap_err().contains("product versions"));
    }
    let mut manifest = original.clone();
    manifest["files"][RECORD]["size"] = json!(1);
    write_checksums(&f.dir, &manifest);
    assert!(f.verify().unwrap_err().contains("manifest size"));
    let mut manifest = original.clone();
    manifest["files"]
        .as_object_mut()
        .unwrap()
        .remove(MAC_RECORD);
    write_checksums(&f.dir, &manifest);
    assert!(f.verify().unwrap_err().contains("required product"));
    let inventory = "evidence/windows/x64/msix.inventory.json";
    let mut record = load(&f.dir, inventory).unwrap();
    record["files"][0]["sha256"] = json!("f".repeat(64));
    emit(&f.dir, inventory, &record);
    seal(&f.dir, original);
    assert!(
        f.verify()
            .unwrap_err()
            .contains("Windows inventory content")
    );
}

#[test]
fn forged_archives_are_reopened_even_if_manifest_and_checksum_list_agree() {
    let f = Fixture::new();
    for path in paths(VERSION) {
        if !path.ends_with(".zip") && !path.ends_with(".msix") && !path.ends_with(".dmg") {
            continue;
        }
        let original = fs::read(f.dir.join(&path)).unwrap();
        let before = f.manifest();
        write(&f.dir, &path, b"broken");
        let mut manifest = before.clone();
        if let Some(key) = path.strip_prefix("macOS/") {
            manifest["products"]["macOS"]["inputChecksums"][key] = json!(sha(b"broken"));
        }
        seal(&f.dir, manifest);
        let error = f.verify().unwrap_err();
        assert!(
            error.contains("invalid ZIP") || error.contains("UDIF"),
            "{path} {error}"
        );
        write(&f.dir, &path, original);
        seal(&f.dir, before);
    }
    f.verify().unwrap();
}

#[test]
fn rejects_duplicate_checksum_lines_unsafe_names_unlisted_and_modified_files() {
    let f = Fixture::new();
    let checks = fs::read_to_string(f.dir.join("SHA256SUMS")).unwrap();
    for invalid in [
        "",
        "../extra",
        "/tmp/extra",
        "a/./file",
        "a//file",
        "C:extra",
        "a\\bad",
        "a\0x",
    ] {
        assert!(sums(format!("{}  {invalid}\n", "0".repeat(64)).as_bytes()).is_err());
    }
    write(&f.dir, "SHA256SUMS", checks.repeat(2));
    assert!(f.verify().unwrap_err().contains("duplicate"));
    write(&f.dir, "SHA256SUMS", &checks);
    write(&f.dir, "unlisted.txt", "extra");
    assert!(f.verify().unwrap_err().contains("extra bundle"));
    fs::remove_file(f.dir.join("unlisted.txt")).unwrap();
    write(&f.dir, "macOS/coderim-preview.rb", "changed");
    assert!(f.verify().unwrap_err().contains("content mismatch"));
}

#[cfg(unix)]
#[test]
fn symlink_substitution_is_rejected_for_source_and_bundle() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let source = f.repo.join("rust/xtask");
    let real = f.repo.join("saved");
    fs::rename(&source, &real).unwrap();
    symlink(&real, &source).unwrap();
    assert!(f.verify().unwrap_err().contains("link"));
    fs::remove_file(&source).unwrap();
    fs::rename(&real, &source).unwrap();
    let member = f.dir.join(RECORD);
    fs::rename(&member, &real).unwrap();
    symlink(&real, &member).unwrap();
    assert!(f.verify().unwrap_err().contains("link"));
}

#[test]
fn replacing_a_verified_file_during_the_last_checkout_pass_invalidates_the_bundle() {
    let f = Fixture::new();
    let second = std::cell::Cell::new(false);
    let result = verify_at(&f.repo, &f.dir, || {
        if second.replace(true) {
            write(
                &f.dir,
                "macOS/coderim-preview.rb",
                "changed during verification",
            );
            write_checksums(&f.dir, &f.manifest());
        }
        Ok(HEAD.into())
    });
    assert!(result.unwrap_err().contains("manifest size"));
}
