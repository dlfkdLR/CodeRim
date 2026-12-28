//! Independent consistency check of the maintained Markdown tables. A checked local
//! test is never counted as a native, account, signing or deployment observation.
mod coverage;

use super::Result;
use std::{collections::BTreeSet, fs, path::Path};

const DOCS: &str = "Documentation/RustRewrite";
// Each character is the category at that phase's one-based ordinal. In particular,
// M6.5 and M9.5 are environment checks; .6 is implementation in both cases.
const PHASES: [&str; 10] = [
    "IIIIE", "IIIEE", "IIIIIE", "IIIIIE", "IIIIIIE", "IIIIIE", "IIIIEI", "IIIIE", "IEEEII",
    "IIIIEI",
];
const DECISIONS: [&str; 8] = ["A1", "A2", "A3", "B1", "B2", "B3", "C1", "C2"];

#[derive(Default, Debug, Clone, Copy)]
struct Count {
    passed: usize,
    total: usize,
}
impl Count {
    fn add(&mut self, passed: bool) {
        self.total += 1;
        self.passed += usize::from(passed);
    }
}

impl std::fmt::Display for Count {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.passed, self.total)
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct Totals {
    implementation: Count,
    environment: Count,
}

#[derive(Default, Debug)]
pub(super) struct Report {
    phases: Totals,
    features: Totals,
    services: Totals,
    changes: Totals,
    platforms: [Count; 4],
    pending: Vec<String>,
}

impl Report {
    pub(super) fn print(&self) {
        println!("Ledger verified · passed / total");
        for (name, result) in [
            ("M0–M9", self.phases),
            ("Features", self.features),
            ("Services", self.services),
            ("Recommendations", self.changes),
        ] {
            println!(
                "{name:<18} implementation {:<7}  environment {}",
                result.implementation.to_string(),
                result.environment
            );
        }
        let [mac, mac_live, win, win_live] = self.platforms;
        println!(
            "Services by environment · Mac native {mac} / live {mac_live} · Windows native {win} / live {win_live}"
        );
        if !self.pending.is_empty() {
            println!("Implementation still open · {}", self.pending.join(", "));
        }
        println!("Release and operational decisions remain separate.");
    }

    pub(super) fn require_implementation(&self) -> Result<()> {
        ensure!(
            self.pending.is_empty()
                && self.phases.implementation.passed == 45
                && self.features.implementation.passed == 74
                && self.services.implementation.passed == 70
                && self.changes.implementation.passed == 15,
            "implementation requires 45 phase checks and 74 feature, 70 service and 15 recommendation rows with evidence"
        );
        Ok(())
    }
}

fn read(docs: &Path, relative: &str) -> Result<String> {
    // Only one cross-directory link, to the maintained CLI contract, is part of
    // the ledger. Don't follow links to local files outside Documentation.
    let mut path = docs.to_owned();
    if relative == "../CLI_WIDGETS.ko.md" {
        path.pop();
        path.push("CLI_WIDGETS.ko.md");
    } else {
        for part in relative.split('/') {
            ensure!(
                !matches!(part, "" | "." | "..") && !part.contains(['\\', ':']),
                "unsafe ledger link"
            );
            path.push(part);
            ensure!(!path.is_symlink(), "linked ledger file {relative}");
        }
    }
    ensure!(
        !path.is_symlink() && path.is_file(),
        "missing ledger file {relative}"
    );
    let text = fs::read_to_string(path).map_err(|_| format!("cannot read {relative}"))?;
    ensure!(!text.trim().is_empty(), "empty ledger file {relative}");
    Ok(text)
}

fn links(text: &str) -> impl Iterator<Item = &str> {
    text.split('[').skip(1).filter_map(|item| {
        let (label, tail) = item.split_once("](")?;
        let (link, _) = tail.split_once(')')?;
        (!label.trim().is_empty()).then_some(link)
    })
}

fn anchor(id: &str) -> String {
    format!(r#"<a id="{id}"></a>"#)
}

fn section<'a>(text: &'a str, id: &str) -> Result<&'a str> {
    let (_, tail) = text
        .split_once(&anchor(id))
        .ok_or_else(|| format!("missing anchor #{id}"))?;
    Ok(tail.split("<a id=").next().unwrap_or_default())
}

fn document(docs: &Path, name: &str) -> Result<String> {
    let text = read(docs, name)?;
    let mut ids = BTreeSet::new();
    for id in text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("<a id="))
    {
        ensure!(ids.insert(id), "{name} duplicate anchor {id}");
    }
    // Many coverage rows intentionally point to the same report.
    for link in links(&text).collect::<BTreeSet<_>>() {
        if link.starts_with("https://") || link.starts_with("http://") {
            continue;
        }
        let (target, fragment) = link.split_once('#').unwrap_or((link, ""));
        if !link.contains('#') && !target.starts_with("evidence/") {
            continue;
        }
        let linked;
        let contents = if target.is_empty() {
            &text
        } else {
            linked = read(docs, target)?;
            &linked
        };
        if link.contains('#') {
            let expected = anchor(fragment);
            ensure!(
                !fragment.is_empty()
                    && contents.lines().filter(|l| l.trim() == expected).count() == 1,
                "{name} broken or ambiguous anchor {link}"
            );
        }
    }
    Ok(text)
}

fn evidence(cell: &str, phase: Option<usize>) -> bool {
    // document() already checked existence, nonempty contents and any fragment.
    links(cell).any(|link| {
        let path = link.split('#').next().unwrap_or_default();
        path.starts_with("evidence/")
            && path.ends_with(".md")
            && phase.is_none_or(|n| path == format!("evidence/M{n}.md"))
    })
}

fn rows(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().map(str::trim).filter_map(|line| {
        let cells: Vec<_> = line
            .strip_prefix('|')?
            .strip_suffix('|')?
            .split('|')
            .map(str::trim)
            .collect();
        (!cells[0].starts_with("---")).then_some(cells)
    })
}

fn checklist(text: &str) -> Result<Vec<(&str, bool)>> {
    text.lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("- ["))
        .map(|line| {
            let (mark, rest) = line.split_once("] **").ok_or("invalid checklist item")?;
            let (title, detail) = rest.split_once("**").ok_or("invalid checklist title")?;
            ensure!(
                matches!(mark, " " | "x") && !detail.trim().is_empty(),
                "invalid check or missing detail for {title}"
            );
            Ok((title, mark == "x"))
        })
        .collect()
}

fn check_totals(row: &[&str], counts: Totals) -> Result<()> {
    ensure!(
        row.len() == 5
            && row[1].trim_matches('*') == counts.implementation.to_string()
            && row[2].trim_matches('*') == counts.environment.to_string(),
        "status.md {} expected implementation {} and environment {}",
        row[0],
        counts.implementation,
        counts.environment
    );
    Ok(())
}

fn phases(acceptance: &str, status: &str, plan: &str, report: &mut Report) -> Result<()> {
    let phases: Vec<_> = rows(section(plan, "milestones")?)
        .filter(|row| row[0] != "단계")
        .collect();
    let (_, stage) = status
        .split_once("## 단계별 상태")
        .ok_or("status.md phase table missing")?;
    let mut table = rows(stage.split("\n## ").next().unwrap_or_default());
    ensure!(
        table
            .next()
            .is_some_and(|header| header.starts_with(&["단계", "구현", "환경"])),
        "status.md missing or reordered phase columns"
    );
    let statuses: Vec<_> = table.collect();
    ensure!(
        phases.len() == 10 && statuses.len() == 11,
        "plan.md or status.md phase table size"
    );
    ensure!(
        checklist(acceptance)?.len() == 58 + DECISIONS.len(),
        "acceptance.md check count"
    );
    for (n, categories) in PHASES.iter().enumerate() {
        let phase = format!("M{n}");
        let key = format!("m{n}");
        let section = section(acceptance, &key)?;
        let status = &statuses[n];
        ensure!(
            phases[n][0].starts_with(&format!("**{phase} "))
                && section.trim_start().starts_with(&format!("## {phase} "))
                && status[0].starts_with(&format!("[{phase} "))
                && status[0].ends_with(&format!("](acceptance.md#{key})")),
            "phase ID mismatch for {phase} across plan, acceptance and status"
        );
        let checks = checklist(section)?;
        ensure!(
            checks.len() == categories.len(),
            "wrong checklist size for {phase}"
        );
        let mut counts = Totals::default();
        for (i, ((title, passed), kind)) in checks.into_iter().zip(categories.chars()).enumerate() {
            let id = format!("{phase}.{}", i + 1);
            let label = if kind == 'I' { "구현" } else { "환경" };
            ensure!(
                title == format!("{id} {label}"),
                "acceptance.md expected {id} {label}"
            );
            if kind == 'I' {
                counts.implementation.add(passed);
                report.phases.implementation.add(passed);
                if !passed {
                    report.pending.push(id);
                }
            } else {
                counts.environment.add(passed);
                report.phases.environment.add(passed);
            }
        }
        check_totals(status, counts)?;
        if counts.implementation.passed + counts.environment.passed > 0 {
            ensure!(
                evidence(status[4], Some(n)),
                "status.md {phase} missing linked phase evidence"
            );
        }
    }
    check_totals(&statuses[10], report.phases)?;
    ensure!(
        statuses[10][0] == "**합계**" && links(statuses[10][4]).any(|p| p == "acceptance.md#final"),
        "status.md missing separate final decisions"
    );
    if let Some((_, summary)) = status.split_once("단계별 검사 ") {
        let passed = report.phases.implementation.passed + report.phases.environment.passed;
        ensure!(
            summary.starts_with(&format!("58개 중 {passed}개 통과")),
            "stale status.md headline, expected {passed}/58"
        );
    }
    let decisions = checklist(section(acceptance, "final")?)?;
    ensure!(
        decisions.iter().map(|(id, _)| *id).eq(DECISIONS),
        "acceptance.md final decision IDs"
    );
    Ok(())
}

pub(super) fn verify(root: &Path) -> Result<Report> {
    let docs = root.join(DOCS);
    let acceptance = document(&docs, "acceptance.md")?;
    let status = document(&docs, "status.md")?;
    let plan = document(&docs, "plan.md")?;
    let mut report = Report::default();
    phases(&acceptance, &status, &plan, &mut report)?;
    coverage::verify(root, &docs, &plan, &mut report)?;
    Ok(report)
}

#[cfg(test)]
mod tests;
