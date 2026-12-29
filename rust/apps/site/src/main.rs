//! Generate both static previews from the same Rust catalog as the desktop.
//! The stable site and public download destinations stay separate.
#![forbid(unsafe_code)]
use coderim_contracts::{CONNECTION_FIELDS, catalog, connection_label_key};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const PAGE: &str = include_str!("../resources/page.html");
const COPY: &str = include_str!("../resources/copy.json");
const MAC: &str = r#""/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" doctor
"/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" tokens --provider codex --period today
"/Applications/CodeRim Preview.app/Contents/Helpers/coderim-preview" usage --format json"#;
const WIN: &str = r#".\CodeRimCLI.exe doctor
.\CodeRimCLI.exe tokens --provider codex --period today
.\CodeRimCLI.exe usage --format json"#;
const MACRECOVER: &str = r#""/Applications/CodeRim Preview.app/Contents/MacOS/coderim-desktop" --recovery-copies
"/Applications/CodeRim Preview.app/Contents/MacOS/coderim-desktop" --recover"#;
const WINRECOVER: &str = r#".\CodeRim.exe --recovery-copies | Out-Host
.\CodeRim.exe --recover | Out-Host"#;
const LEAD: &[&str] = &[
    "codex",
    "claude",
    "cursor",
    "copilot",
    "gemini-cli",
    "gemini",
    "opencode",
    "glm",
    "ollama",
    "ollama-local",
    "openai",
    "openrouter",
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    ko: String,
    en: String,
}
type Labels = BTreeMap<String, Label>;

#[derive(Serialize)]
struct Entry<'a> {
    id: &'a str,
    name: &'a str,
    icon: String,
    en: &'a str,
    ko: &'a str,
    paid: bool,
    fields: &'a [String],
    units: &'a [String],
}
#[derive(Serialize)]
struct Site<'a> {
    version: &'a str,
    labels: Labels,
    providers: Vec<Entry<'a>>,
}

fn valid_label(text: &str) -> bool {
    !text.trim().is_empty() && !text.chars().any(char::is_control)
}

fn load_fields(text: &str) -> Result<Labels> {
    let labels: Labels = serde_json::from_str(text)?;
    if !labels
        .values()
        .all(|v| valid_label(&v.ko) && valid_label(&v.en))
    {
        return Err("Each field requires two labels".into());
    }
    Ok(labels)
}

fn provider_data(site: &Path) -> Result<Site<'static>> {
    let mut providers = Vec::new();
    let labels = load_fields(CONNECTION_FIELDS)?;
    let mut ids = BTreeSet::new();
    let mut used = BTreeSet::new();
    for row in catalog() {
        let id = row.id.as_str();
        let name = row.display_name();
        if !ids.insert(id)
            || id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || ![name, &row.guide, &row.guide_ko]
                .into_iter()
                .all(valid_label)
            || !name.is_ascii()
            || name.len() + id.len() + 1 > 480
        {
            return Err(format!("Invalid provider {id}").into());
        }
        let icon = if row.logo.starts_with("Glyph-") || id == "codex" {
            format!("{id}.svg")
        } else {
            row.logo.clone()
        };
        if !icon.ends_with(".svg")
            || !icon
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
            || !site
                .join("assets/providers")
                .join(&icon)
                .symlink_metadata()?
                .is_file()
        {
            return Err(format!("Missing logo for {id}").into());
        }
        for field in &row.fields {
            used.insert(connection_label_key(id, field));
        }
        providers.push(Entry {
            id,
            name,
            icon,
            en: &row.guide,
            ko: &row.guide_ko,
            paid: row.paid,
            fields: &row.fields,
            units: &row.units,
        });
    }
    if providers.len() != 70 || used != labels.keys().map(String::as_str).collect() {
        return Err("Catalog or label coverage changed".into());
    }
    providers.sort_by_cached_key(|v| {
        (
            LEAD.iter().position(|&x| x == v.id).unwrap_or(LEAD.len()),
            v.name.to_ascii_lowercase(),
        )
    });
    Ok(Site {
        version: VERSION,
        labels,
        providers,
    })
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[derive(Clone, Copy)]
enum Locale {
    Ko,
    En,
}
impl Locale {
    fn choose<'a>(self, ko: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Ko => ko,
            Self::En => en,
        }
    }
    fn pair(self, ko: &str, en: &str) -> String {
        let alt = self.choose(en, ko);
        format!(
            "data-alt=\"{}\">{}",
            escape(alt),
            escape(self.choose(ko, en))
        )
    }
    fn filename(self) -> &'static str {
        self.choose("preview.html", "preview-en.html")
    }
}

fn builds() -> String {
    [
        (
            "macOS 14+ · Apple Silicon / Intel",
            format!("CodeRim-Preview-{VERSION}-macOS-universal.zip"),
        ),
        (
            "Windows · x64",
            format!("CodeRim-Rust-Windows-{VERSION}-x64-preview.zip"),
        ),
        (
            "Windows · ARM64",
            format!("CodeRim-Rust-Windows-{VERSION}-arm64-preview.zip"),
        ),
    ]
    .into_iter()
    .map(|(name, file)| format!("<dt>{name}</dt><dd>{file}</dd>"))
    .collect()
}

fn card(data: &Site<'_>, item: &Entry<'_>, locale: Locale) -> String {
    let name = escape(item.name);
    let icon = &item.icon;
    let paid = u8::from(item.paid);
    let id = item.id;
    let mut details = format!("<p {}</p>", locale.pair(item.ko, item.en));
    if !item.fields.is_empty() {
        let text = |lang: Locale| {
            let names = item
                .fields
                .iter()
                .map(|key| {
                    let field = &data.labels[connection_label_key(id, key)];
                    lang.choose(&field.ko, &field.en)
                })
                .collect::<Vec<_>>()
                .join(" / ");
            format!("{}  {names}", lang.choose("설정 항목", "Settings"))
        };
        details.push_str(&format!(
            "<small {}</small>",
            locale.pair(&text(Locale::Ko), &text(Locale::En))
        ));
    }
    if item.paid {
        let hint = locale.pair(
            "확인할 때마다 승인이 필요하며 비용이 발생할 수 있습니다.",
            "Each check requires approval and may incur charges.",
        );
        details.push_str(&format!("<em {hint}</em>"));
    }
    format!(
        r#"        <li data-paid="{paid}"><div><span class="mark" aria-hidden="true" style="--asset:url(assets/providers/{icon})"></span><div><strong>{name}</strong><code>{id}</code></div></div><div>{details}</div></li>"#
    )
}

fn page(data: &Site<'_>, locale: Locale, wasm: bool) -> Result<String> {
    let mut labels = load_fields(COPY)?;
    let mut out = String::with_capacity(96000);
    let mut parts = PAGE.split("{{");
    out.push_str(parts.next().unwrap_or_default());
    for section in parts {
        let (key, rest) = section.split_once("}}").ok_or("Unclosed placeholder")?;
        let translated;
        let value = match key {
            "lang" => locale.choose("ko", "en"),
            "title" => locale.choose("CodeRim · Rust 시험판 안내", "CodeRim · Rust preview guide"),
            "switch" => locale.choose("English", "한국어"),
            "other" => locale.choose(Locale::En.filename(), Locale::Ko.filename()),
            "other-lang" => locale.choose("en", "ko"),
            "placeholder" => locale.choose("서비스 이름 또는 ID 검색", "Search by name or ID"),
            "version" => data.version,
            "builds" => &builds(),
            "mac_cli" => &escape(MAC),
            "win_cli" => &escape(WIN),
            "mac_recovery" => &escape(MACRECOVER),
            "win_recovery" => &escape(WINRECOVER),
            "matcher" if wasm => " data-matcher=\"preview-search.wasm\"",
            "matcher" => "",
            "catalog" => &data
                .providers
                .iter()
                .map(|p| card(data, p, locale))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => {
                let id = key.strip_prefix("text:").ok_or("Unknown placeholder")?;
                let v = labels.remove(id).ok_or("Unknown or duplicate copy key")?;
                translated = locale.pair(&v.ko, &v.en);
                &translated
            }
        };
        out.push_str(value);
        out.push_str(rest);
    }
    if !labels.is_empty() {
        return Err("Unused translations".into());
    }
    Ok(out)
}

fn generated(site: &Path, wasm: bool) -> Result<BTreeMap<&'static str, String>> {
    let data = provider_data(site)?;
    let mut out = BTreeMap::new();
    for lang in [Locale::Ko, Locale::En] {
        out.insert(lang.filename(), page(&data, lang, wasm)?);
    }
    out.insert(
        "preview-providers.json",
        format!("{}\n", serde_json::to_string_pretty(&data)?),
    );
    Ok(out)
}

fn verify(site: &Path) -> Result<()> {
    for (path, content) in generated(site, false)? {
        if fs::read(site.join(path))? != content.as_bytes() {
            return Err(
                format!("Stale {path}. Run cargo run --locked -p coderim-site -- --write").into(),
            );
        }
    }
    Ok(())
}

fn create(path: &Path, data: &[u8]) -> Result<()> {
    let mut file = fs::File::create_new(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}

fn copy_assets(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for child in fs::read_dir(from)? {
        let child = child?;
        let path = child.path();
        let name = child.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        if child.file_type()?.is_dir() {
            copy_assets(&path, &to.join(&name))?;
        } else if child.file_type()?.is_file()
            && matches!(
                path.extension().and_then(OsStr::to_str),
                Some("svg" | "png" | "webp" | "txt" | "jpg" | "avif")
            )
        {
            create(&to.join(name), &fs::read(path)?)?;
        } else {
            return Err("Unexpected asset in site tree".into());
        }
    }
    Ok(())
}

fn bundle(site: &Path, dest: &Path, wasm: &Path) -> Result<()> {
    verify(site)?;
    let module = fs::read(wasm)?;
    if !module.starts_with(b"\0asm\x01\x00\x00\x00") {
        return Err("Expected compiled site matcher".into());
    }
    let files = generated(site, true)?;
    fs::create_dir(dest)?;
    for (name, content) in files {
        create(&dest.join(name), content.as_bytes())?;
    }
    create(&dest.join("preview-search.wasm"), &module)?;
    copy_assets(&site.join("assets"), &dest.join("assets"))?;
    for file in [
        "index.html",
        "app.js",
        "styles.css",
        "providers.js",
        "terminal-examples.js",
        "preview.js",
        "preview.css",
        "robots.txt",
        "sitemap.xml",
        "vercel.json",
    ] {
        let path = site.join(file);
        if !path.symlink_metadata()?.is_file() {
            return Err("Unexpected site entry".into());
        }
        create(&dest.join(file), &fs::read(path)?)?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../website");
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [mode] if mode == "--check" => verify(&site)?,
        [mode] if mode == "--write" => {
            for (path, content) in generated(&site, false)? {
                let dest = site.join(path);
                coderim_contracts::write_atomic(&dest, content.as_bytes())?;
                // These are public web assets. Keep application data private.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::File::open(&dest)?.set_permissions(fs::Permissions::from_mode(0o644))?;
                }
            }
            verify(&site)?;
        }
        [mode, dest, wasm] if mode == "--bundle" => {
            bundle(&site, &PathBuf::from(dest), &PathBuf::from(wasm))?
        }
        _ => {
            return Err(
                "usage: coderim-site --check | --write | --bundle NEW_DIR MATCHER.wasm".into(),
            );
        }
    }
    println!("CodeRim {VERSION} · ko + en · {} services", catalog().len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_files_use_lf_in_both_static_and_wasm_builds() {
        let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../website");
        for wasm in [false, true] {
            for (name, text) in generated(&site, wasm).unwrap() {
                assert!(text.ends_with('\n') && !text.contains('\r'), "{name}");
            }
        }
    }

    #[test]
    fn static_pages_contain_versions_bilingual_content_and_all_providers() {
        let site = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../website");
        let generated = generated(&site, false).unwrap();
        for (file, lang, heading) in [
            ("preview.html", "ko", "Rust 시험판 사용 안내"),
            ("preview-en.html", "en", "Try the Rust preview"),
        ] {
            let page = &generated[file];
            assert!(page.contains(&format!("<html lang=\"{lang}\"")));
            assert!(page.contains(&format!(">{heading}</h1>")));
            assert!(!page.contains("{{"));
            assert_eq!(page.matches("<li ").count(), 70);
            assert_eq!(page.matches("<em ").count(), 3);
            assert_eq!(page.matches("<dd>").count(), 3);
            for row in catalog() {
                assert!(page.contains(&format!("<code>{}</code>", row.id)));
            }
            for command in [MAC, WIN, MACRECOVER, WINRECOVER] {
                assert!(page.contains(&escape(command)));
            }
        }
        verify(&site).unwrap();
    }
    #[test]
    fn text_and_attributes_are_escaped_and_incomplete_labels_fail() {
        assert_eq!(
            escape("<a title=\"a&b\">'x'"),
            "&lt;a title=&quot;a&amp;b&quot;&gt;&#39;x&#39;"
        );
        assert!(load_fields(r#"{"field":{"ko":" ","en":"Settings"}}"#).is_err());
        assert!(load_fields(r#"{"field":{"ko":"제목"}}"#).is_err());
    }
}
