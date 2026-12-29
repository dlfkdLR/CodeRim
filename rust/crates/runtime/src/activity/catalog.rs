//! Read-only, in-memory Codex names. Never use a path from SQLite to open a
//! transcript. Only the normal source scan may enumerate local rollout files.
//! Titles are optional labels for known sessions, not evidence of usage.
use super::{IndexItem, identifier, open_database};
use coderim_ingest::{Platform, Source, session_key};
use coderim_storage::{DisplaySearch, SessionTotal};
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Connection, Row, types::ValueRef};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

/// Opaque storage session key → display title and project. Empty fields mean
/// no valid label. Do not persist the map or use it in privacy mode.
pub type CodexNames = BTreeMap<String, (String, String)>;

/// Read labels without starting activity monitoring. Call from a worker using
/// the same profile, deletion cutoff and upper time bound as the usage query.
pub fn codex_names(
    root: &Path,
    platform: Platform,
    cutoff_ms: Option<i64>,
    now_ms: i64,
) -> CodexNames {
    codex_names_matching(root, platform, cutoff_ms, now_ms, "").0
}

/// Also match opaque and source IDs without returning the source IDs. The
/// second result is empty for a blank query. Only use this metadata to label
/// or select rows already in the usage database, never to add to its totals.
pub fn codex_names_matching(
    root: &Path,
    platform: Platform,
    cutoff_ms: Option<i64>,
    now_ms: i64,
    query: &str,
) -> (CodexNames, BTreeSet<String>) {
    let (names, matches, _) = codex_labels_matching(root, platform, cutoff_ms, now_ms, query);
    (names, matches)
}

/// Also distinguish different saved projects under the same generic directory.
/// The last map contains ephemeral session key → opaque project key pairs.
/// Hash only catalogue IDs in a separate namespace, never a directory path.
pub fn codex_labels_matching(
    root: &Path,
    platform: Platform,
    cutoff_ms: Option<i64>,
    now_ms: i64,
    query: &str,
) -> (CodexNames, BTreeSet<String>, BTreeMap<String, String>) {
    let needle = DisplaySearch::new(query);
    let mut names = CodexNames::new();
    let mut matches = BTreeSet::new();
    let mut keys = BTreeMap::new();
    let result = read(root, platform, cutoff_ms, now_ms, |item, _, project_id| {
        if !needle.is_empty() && (needle.matches_id(&item.id) || needle.matches_id(&item.key)) {
            matches.insert(item.key.clone());
        }
        if let Some(id) = project_id {
            let material = format!("codex-index-project\0{id}");
            let digest = session_key(Source::Codex, &material, platform);
            keys.insert(item.key.clone(), format!("index-{digest}"));
        }
        names.insert(item.key, (item.title, item.project));
    });
    if result.is_err() {
        return Default::default();
    }
    (names, matches, keys)
}

/// Match before pagination. Dates use the display time zone. Do not format
/// a date for every row on common searches for a name or ID.
pub fn matching_chats<'a>(
    entries: &'a [IndexItem],
    query: &str,
    zone: &TimeZone,
    show_projects: bool,
) -> impl Iterator<Item = (usize, &'a IndexItem)> + use<'a> {
    matching_visible_chats(
        entries,
        DisplaySearch::new(query),
        zone,
        show_projects,
        true,
    )
}

pub fn matching_visible_chats<'a>(
    entries: &'a [IndexItem],
    needle: DisplaySearch,
    zone: &TimeZone,
    show_projects: bool,
    show_time: bool,
) -> impl Iterator<Item = (usize, &'a IndexItem)> + use<'a> {
    let mut dates = DateSearch::new(zone, &needle, show_time);
    entries.iter().enumerate().filter(move |(_, entry)| {
        needle.is_empty()
            || needle.matches_id(&entry.id)
            || needle.matches_id(&entry.key)
            || needle.matches(&entry.title)
            || (show_projects && needle.matches(&entry.project))
            || (entry.at > 0 && dates.matches(entry.at, &needle))
    })
}

pub struct ChatPage<'a> {
    pub entries: Vec<(usize, &'a IndexItem)>,
    pub offset: usize,
    pub total: usize,
}

/// Count all filtered results but retain only one page. When a refresh
/// removes the requested page, preserve the last nonempty page instead.
pub fn chat_page<'a>(
    entries: impl Iterator<Item = (usize, &'a IndexItem)>,
    page: usize,
    page_size: std::num::NonZeroUsize,
) -> ChatPage<'a> {
    let size = page_size.get();
    let target = page.saturating_mul(size);
    let mut rows = Vec::new();
    let mut offset = 0;
    let mut total = 0;
    for entry in entries {
        if rows.len() == size {
            if offset == target {
                total += 1;
                continue;
            }
            rows.clear();
            offset = total;
        }
        rows.push(entry);
        total += 1;
    }
    ChatPage {
        entries: rows,
        offset,
        total,
    }
}

/// Catalog order is usually chronological. Share the comparison for all
/// entries that present the same minute, without keeping a second catalog.
pub(crate) struct DateSearch {
    zone: TimeZone,
    enabled: bool,
    last: Option<(i64, bool)>,
}

impl DateSearch {
    pub(crate) fn new(zone: &TimeZone, needle: &DisplaySearch, visible: bool) -> Self {
        Self {
            zone: zone.clone(),
            enabled: visible && needle.is_date(),
            last: None,
        }
    }

    pub(crate) fn matches(&mut self, at: i64, needle: &DisplaySearch) -> bool {
        if !self.enabled {
            return false;
        }
        let minute = at.div_euclid(60_000);
        if let Some((previous, hit)) = self.last
            && previous == minute
        {
            return hit;
        }
        let hit = Timestamp::from_millisecond(at).is_ok_and(|t| {
            needle.matches_id(
                &t.to_zoned(self.zone.clone())
                    .strftime("%Y-%m-%d %H:%M")
                    .to_string(),
            )
        });
        self.last = Some((minute, hit));
        hit
    }
}

pub(super) fn text<'a>(row: &'a Row<'_>, index: usize) -> Option<&'a str> {
    std::str::from_utf8(row.get_ref(index).ok()?.as_bytes().ok()?).ok()
}

fn number(row: &Row<'_>, index: usize) -> Option<i64> {
    match row.get_ref(index).ok()? {
        ValueRef::Integer(value) => Some(value),
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok()?.trim().parse().ok(),
        _ => None,
    }
}

fn flag(row: &Row<'_>, index: usize) -> Option<bool> {
    match number(row, index) {
        Some(1) => Some(true),
        Some(0) => Some(false),
        _ => match text(row, index)?.trim() {
            s if s.eq_ignore_ascii_case("true") => Some(true),
            s if s.eq_ignore_ascii_case("false") => Some(false),
            _ => None,
        },
    }
}

pub(super) fn label(s: &str) -> Option<&str> {
    if s.len() > 640 {
        return None;
    }
    let s = s.trim();
    (!s.is_empty()
        && s.chars().count() <= 160
        && !s.contains(char::is_control)
        && !s.starts_with("# Files mentioned by the user:")
        && !["/", "codex", ".codex", "unknown project"]
            .iter()
            .any(|v| s.eq_ignore_ascii_case(v)))
    .then_some(s)
}

fn nickname(source: &str) -> Option<String> {
    if source.len() > 8192 || !source.trim_start().starts_with('{') {
        return None;
    }
    let metadata = serde_json::from_str::<serde_json::Value>(source).ok()?;
    metadata
        .pointer("/subagent/thread_spawn/agent_nickname")?
        .as_str()
        .and_then(label)
        .map(str::to_owned)
}

fn labels(db: &Connection, query: &str) -> rusqlite::Result<BTreeMap<String, String>> {
    let mut statement = db.prepare(query)?;
    let mut rows = statement.query([])?;
    let mut labels = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if let Some(id) = text(row, 0).filter(|id| !id.is_empty() && id.len() <= 256)
            && let Some(name) = text(row, 1).and_then(label)
        {
            labels
                .entry(id.to_owned())
                .or_insert_with(|| name.to_owned());
        }
    }
    Ok(labels)
}

pub(super) fn project_from_cwd<'a>(cwd: &'a str, title: &'a str) -> &'a str {
    let mut parts = cwd.rsplit(['/', '\\']).filter(|s| !s.is_empty());
    let Some(folder) = parts.next() else {
        return "";
    };
    // A desktop task created with no project gets its own generated folder.
    if let (Some(day), Some(codex), Some(docs)) = (parts.next(), parts.next(), parts.next())
        && codex.eq_ignore_ascii_case("codex")
        && docs.eq_ignore_ascii_case("documents")
        && day.len() == 10
        && day.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 4 | 7) {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return "";
    }
    label(folder).unwrap_or(title)
}

/// Only interpolate fixed column names. Reading each optional field
/// independently keeps mixed SQLite types in one row from dropping all rows.
fn query(db: &Connection) -> rusqlite::Result<String> {
    let columns = db
        .prepare("PRAGMA table_info(threads)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    let optional = |field: &str, bound: usize| {
        if !columns.contains(field) {
            "NULL".to_owned()
        } else if bound == 0 {
            field.to_owned()
        } else {
            // SQLite text substrings silently terminate at an embedded NUL.
            // Bound in bytes first and validate the complete label in Rust.
            format!("substr(CAST({field} AS BLOB),1,{bound})")
        }
    };
    let stamp = |field: &str| {
        let ms = optional(&format!("{field}_ms"), 0);
        let seconds = optional(field, 0);
        format!("coalesce({ms},{seconds}*1000)")
    };
    let fields = [
        "substr(CAST(id AS BLOB),1,161)".to_owned(),
        optional("name", 641),
        optional("title", 641),
        optional("source", 8193),
        optional("archived", 0),
        optional("tokens_used", 0),
        stamp("created_at"),
        stamp("updated_at"),
        optional("reasoning_effort", 33),
        optional("daybreak_enabled", 0),
        optional("project_id", 257),
        optional("cwd", 4097),
        optional("rollout_path", 4097),
        optional("agent_nickname", 641),
    ];
    // No SQL row limit. Only paginate after applying the search criteria.
    Ok(format!("SELECT {} FROM threads", fields.join(",")))
}

fn read(
    root: &Path,
    platform: Platform,
    cutoff: Option<i64>,
    now: i64,
    mut visit: impl FnMut(IndexItem, &str, Option<&str>),
) -> rusqlite::Result<()> {
    let db = open_database(&root.join("state_5.sqlite"))?;
    let projects = labels(
        &db,
        "SELECT substr(CAST(id AS BLOB),1,257),substr(CAST(name AS BLOB),1,641) FROM projects",
    )
    .unwrap_or_default();
    let desktop = open_database(&root.join("sqlite/codex-dev.db"))
        .and_then(|db| {
            labels(
                &db,
                "SELECT substr(CAST(thread_id AS BLOB),1,257),substr(CAST(display_title AS BLOB),1,641)
                 FROM local_thread_catalog ORDER BY source_updated_at DESC",
            )
        })
        .unwrap_or_default();
    let mut stmt = db.prepare(&query(&db)?)?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let Some(id) = text(row, 0).filter(|id| identifier(id)) else {
            continue;
        };
        let created = number(row, 6);
        let updated = number(row, 7);
        // Changing an archive flag or title can advance updated_at without
        // creating a new chat. Never reintroduce a cleared name or lifetime
        // counter, even if the creation column is missing in an older schema.
        if created
            .into_iter()
            .chain(updated)
            .any(|at| at > now || at > 4_102_444_800_000)
            || cutoff.is_some_and(|t| {
                created.is_none_or(|at| at <= t || at <= 0) || updated.is_some_and(|at| at <= t)
            })
        {
            continue;
        }
        let source = text(row, 3).unwrap_or_default();
        let title = text(row, 1)
            .and_then(label)
            .or_else(|| desktop.get(id).map(String::as_str))
            .or_else(|| text(row, 2).and_then(label))
            .or_else(|| text(row, 13).and_then(label))
            .map(str::to_owned)
            .or_else(|| nickname(source))
            .unwrap_or_default();
        let project_id = text(row, 10).filter(|s| {
            !s.trim().is_empty()
                && s.len() <= 256
                && !s.contains(['/', '\\'])
                && !s.contains(char::is_control)
        });
        // A key tells analytics that the label is a saved project name.
        // A dangling project ID must not promote a fallback chat title to
        // a project label when session display is disabled.
        let project_id = project_id.filter(|id| projects.contains_key(*id));
        let project = project_id
            .and_then(|id| projects.get(id))
            .map(String::as_str)
            .unwrap_or_else(|| {
                let cwd = text(row, 11)
                    .filter(|s| s.len() <= 4096)
                    .unwrap_or_default();
                project_from_cwd(cwd, &title)
            })
            .to_owned();
        let source = match source {
            "cli" => "CLI",
            "vscode" => "VS Code",
            "appServer" | "desktop" => "Desktop",
            "cloud" | "remote" => "Remote",
            _ if source.contains("subagent") => "Subagent",
            _ => "Codex",
        };
        let item = IndexItem {
            key: session_key(Source::Codex, id, platform),
            id: id.to_owned(),
            title,
            project,
            at: updated.filter(|&at| at > 0).unwrap_or_default(),
            source: source.to_owned(),
            archived: flag(row, 4).unwrap_or_default(),
            tokens: number(row, 5).filter(|n| (1..=1_000_000_000_000).contains(n)),
            effort: text(row, 8)
                .and_then(label)
                .filter(|e| e.len() <= 32)
                .map(str::to_owned),
            fast: flag(row, 9),
            index_only: true,
        };
        visit(item, text(row, 12).unwrap_or_default(), project_id);
    }
    Ok(())
}

/// Compare only names discovered inside the two approved roots. A moved
/// rollout may retain a stale path in SQLite, so also index the standard
/// rollout filename by thread ID. Unknown scans cannot prove absence.
#[derive(Default)]
pub(super) struct Rollouts {
    stems: BTreeSet<String>,
    incomplete: bool,
}
impl Rollouts {
    #[cfg(test)]
    pub(super) fn discover(root: &Path) -> (Self, Vec<PathBuf>) {
        Self::discover_while(root, Platform::Mac, || true)
    }
    pub(super) fn discover_while(
        root: &Path,
        platform: Platform,
        keep_running: impl Fn() -> bool,
    ) -> (Self, Vec<PathBuf>) {
        let mut known = Self::default();
        let mut scan = |leaf: &str| {
            let path = root.join(leaf);
            if matches!(fs::symlink_metadata(&path), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                return Vec::new();
            }
            let Ok((files, missing)) =
                coderim_storage::discover_while(&path, platform, false, &keep_running)
            else {
                known.incomplete = true;
                return Vec::new();
            };
            known.incomplete |= missing != 0;
            for path in &files {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    known.stems.insert(stem.to_owned());
                    if let Some(rest) = stem.strip_prefix("rollout-") {
                        // rollout-YYYY-MM-DDTHH-MM-SS-<thread>.jsonl
                        let id = rest
                            .get(19..)
                            .and_then(|s| s.strip_prefix('-'))
                            .unwrap_or(rest);
                        known.stems.insert(id.to_owned());
                    }
                }
            }
            files
        };
        let active = scan("sessions");
        scan("archived_sessions");
        (known, active)
    }

    fn missing(&self, id: &str, path: &str) -> bool {
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        !self.incomplete
            && path.len() <= 4096
            && !self.stems.contains(id)
            && !name
                .strip_suffix(".jsonl")
                .is_some_and(|s| self.stems.contains(s))
    }
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) items: std::sync::Arc<Vec<IndexItem>>,
    // Metadata for live turns can precede the first recorded token. It
    // cannot become a searchable lifetime counter just because of that.
    metadata: BTreeMap<String, IndexItem>,
}
impl Catalog {
    pub(super) fn get(&self, key: &str) -> Option<&IndexItem> {
        self.metadata
            .get(key)
            .or_else(|| self.items.iter().find(|item| item.key == key))
    }
    pub(super) fn load(
        root: &Path,
        platform: Platform,
        cutoff: Option<i64>,
        now: i64,
        totals: &BTreeMap<String, SessionTotal>,
        rollouts: &Rollouts,
    ) -> Self {
        let mut items = Vec::new();
        let mut metadata = BTreeMap::new();
        let result = read(root, platform, cutoff, now, |mut item, path, _| {
            if let Some(total) = totals.get(&item.key) {
                item.index_only = false;
                item.tokens = Some(total.tokens);
            } else if item.tokens.is_none() || !rollouts.missing(&item.id, path) {
                metadata.insert(item.key.clone(), item);
                return;
            }
            items.push(item);
        });
        if result.is_err() {
            return Self::default();
        }
        items.sort_unstable_by(|a, b| b.at.cmp(&a.at).then_with(|| a.key.cmp(&b.key)));
        Self {
            items: items.into(),
            metadata,
        }
    }
}

#[cfg(test)]
mod tests;
