use super::{Report, Totals, document, evidence, links, rows, section};
use crate::{CATALOG, Result};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

fn service_id(cell: &str) -> Result<&str> {
    let id = cell
        .strip_prefix('`')
        .and_then(|s| s.strip_suffix('`'))
        .ok_or("expected service ID")?;
    ensure!(
        !id.is_empty()
            && id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
        "invalid service ID"
    );
    Ok(id)
}

fn assignments(plan: &str, services: bool) -> Result<BTreeMap<&str, &str>> {
    let (anchor, header) = if services {
        ("providers", "묶음")
    } else {
        ("coverage", "완료 단계")
    };
    let mut ids = BTreeMap::new();
    let mut groups = BTreeSet::new();
    for row in rows(section(plan, anchor)?).filter(|row| row[0] != header) {
        ensure!(row.len() == 4, "invalid plan.md #{anchor} row");
        let (group, names, count) = if services {
            let (group, _) = row[0].split_once(" · M").ok_or("invalid provider group")?;
            ensure!(
                matches!(group, "A" | "B" | "C" | "D" | "E" | "F"),
                "invalid group {group}"
            );
            (group, row[2], row[1])
        } else {
            ensure!(
                matches!(row[0].as_bytes(), [b'M', b'2'..=b'8']),
                "invalid feature phase"
            );
            (row[0], row[1], row[2])
        };
        let names = names.split(',').map(str::trim);
        ensure!(
            names.clone().count().to_string() == count && groups.insert(group),
            "plan.md duplicate group or stale count for {group}"
        );
        for name in names {
            let id = if services { service_id(name)? } else { name };
            ensure!(ids.insert(id, group).is_none(), "duplicate plan.md ID {id}");
        }
    }
    ensure!(
        groups.len() == if services { 6 } else { 7 },
        "plan.md missing {anchor} groups"
    );
    Ok(ids)
}

fn record(
    id: &str,
    implementation: &str,
    environment: &[&str],
    proof: &str,
    totals: &mut Totals,
    pending: &mut Vec<String>,
) -> Result<()> {
    for status in std::iter::once(&implementation).chain(environment) {
        ensure!(
            matches!(*status, "—" | "진행" | "검증" | "통과" | "실패" | "대기"),
            "coverage.md invalid result for {id}"
        );
    }
    let passed = implementation == "통과";
    if passed || environment.contains(&"통과") {
        ensure!(
            evidence(proof, None),
            "coverage.md missing evidence for {id}"
        );
    }
    totals.implementation.add(passed);
    totals
        .environment
        .add(environment.iter().all(|s| *s == "통과"));
    if !passed {
        pending.push(id.into());
    }
    Ok(())
}

fn features(source: &str, plan: &str, coverage: &str, report: &mut Report) -> Result<()> {
    let mut described = BTreeMap::new();
    for row in rows(source).filter(|row| row[0] != "ID") {
        ensure!(
            row.len() >= 3 && described.insert(row[0], (row[1], row[2])).is_none(),
            "invalid or duplicate features.md ID {}",
            row[0]
        );
    }
    let mut assigned = assignments(plan, false)?;
    for row in rows(section(coverage, "features")?).filter(|row| row[0] != "ID") {
        let id = row[0];
        ensure!(
            row.len() == 7
                && assigned.remove(id) == Some(row[3])
                && described.remove(id) == Some((row[1], row[2])),
            "feature {id} missing, repeated or inconsistent with plan.md and features.md"
        );
        record(
            id,
            row[4],
            &[row[5]],
            row[6],
            &mut report.features,
            &mut report.pending,
        )?;
    }
    ensure!(
        report.features.implementation.total == 74 && described.is_empty() && assigned.is_empty(),
        "expected 74 unique feature rows in all three tables"
    );
    Ok(())
}

#[derive(Deserialize)]
struct Service {
    id: String,
    group: String,
}

fn platforms(cell: &str) -> Result<(&str, &str)> {
    cell.split_once(" / ")
        .ok_or_else(|| "coverage.md requires native / live service results".into())
}

fn services(
    source: &str,
    catalog: &Path,
    plan: &str,
    coverage: &str,
    report: &mut Report,
) -> Result<()> {
    let mut described = BTreeSet::new();
    for row in rows(source).filter(|row| row[0] != "ID") {
        ensure!(
            described.insert(service_id(row[0])?),
            "duplicate providers.md ID {}",
            row[0]
        );
    }
    let mut assigned = assignments(plan, true)?;
    let entries: Vec<Service> =
        serde_json::from_slice(&fs::read(catalog).map_err(|_| "missing Rust catalog")?)
            .map_err(|_| "invalid Rust catalog")?;
    let mut providers = BTreeMap::new();
    for entry in entries {
        ensure!(
            providers.insert(entry.id, entry.group).is_none(),
            "duplicate service in Rust catalog"
        );
    }
    for row in rows(section(coverage, "providers")?).filter(|row| row[0] != "ID") {
        let id = service_id(row[0])?;
        ensure!(
            row.len() == 7
                && described.remove(id)
                && assigned.remove(id) == Some(row[2])
                && providers.remove(id).as_deref() == Some(row[2]),
            "service {id} missing, repeated or inconsistent with plan.md, providers.md and the Rust catalog"
        );
        let (mac, mac_live) = platforms(row[4])?;
        let (win, win_live) = platforms(row[5])?;
        let env = [mac, mac_live, win, win_live];
        record(
            id,
            row[3],
            &env,
            row[6],
            &mut report.services,
            &mut report.pending,
        )?;
        for (tally, value) in report.platforms.iter_mut().zip(env) {
            tally.add(value == "통과");
        }
    }
    ensure!(
        report.services.implementation.total == 70
            && described.is_empty()
            && assigned.is_empty()
            && providers.is_empty(),
        "expected 70 unique services in all four inventories"
    );
    Ok(())
}

fn changes(source: &str, plan: &str, coverage: &str, report: &mut Report) -> Result<()> {
    let mut described = BTreeSet::new();
    for heading in source.lines().filter_map(|line| line.strip_prefix("### ")) {
        let (id, _) = heading
            .split_once(". ")
            .ok_or("invalid improvement heading")?;
        ensure!(described.insert(id), "repeated recommendation {id}");
    }
    for name in rows(source).filter_map(|row| row[0].strip_prefix("**")) {
        let (id, _) = name.split_once(" · ").ok_or("invalid recommendation ID")?;
        ensure!(described.insert(id), "repeated recommendation {id}");
    }
    let mut assigned = BTreeMap::new();
    for row in rows(section(plan, "recommendations")?).filter(|row| row[0] != "제안") {
        let (id, name) = row[0]
            .split_once(' ')
            .ok_or("invalid plan.md recommendation")?;
        ensure!(
            row.len() == 4 && assigned.insert(id, (name, row[1])).is_none(),
            "invalid or duplicate plan.md recommendation {id}"
        );
    }
    for row in rows(section(coverage, "changes")?).filter(|row| row[0] != "ID") {
        let id = row[0];
        ensure!(
            row.len() == 6
                && matches!(
                    id.as_bytes(),
                    [b'I', b'1'..=b'6'] | [b'R', b'1'..=b'4'] | [b'F', b'1'..=b'5']
                )
                && described.remove(id)
                && assigned.remove(id) == Some((row[1], row[2])),
            "recommendation {id} missing, repeated or inconsistent with recommendations.md and plan.md"
        );
        record(
            id,
            row[3],
            &[row[4]],
            row[5],
            &mut report.changes,
            &mut report.pending,
        )?;
    }
    ensure!(
        report.changes.implementation.total == 15 && described.is_empty() && assigned.is_empty(),
        "expected 15 unique recommendation rows in all three tables"
    );
    Ok(())
}

pub(super) fn verify(root: &Path, docs: &Path, plan: &str, report: &mut Report) -> Result<()> {
    let coverage = document(docs, "coverage.md")?;
    ensure!(
        rows(&coverage).count() == 74 + 70 + 15 + 3,
        "coverage.md unexpected number of table rows"
    );
    for (name, reference, columns) in [
        (
            "features",
            "plan.md#coverage",
            &["ID", "기능", "범위", "단계", "구현", "환경", "증거"][..],
        ),
        (
            "providers",
            "plan.md#providers",
            &[
                "ID",
                "서비스",
                "묶음",
                "구현",
                "Mac 네이티브 / 실환경",
                "Win 네이티브 / 실환경",
                "증거",
            ][..],
        ),
        (
            "changes",
            "plan.md#recommendations",
            &["ID", "변경", "단계", "구현", "환경", "증거"][..],
        ),
    ] {
        let content = section(&coverage, name)?;
        ensure!(
            rows(content).next().is_some_and(|header| header == columns),
            "coverage.md #{name} missing or reordered columns"
        );
        ensure!(
            links(content).any(|link| link == reference),
            "coverage.md #{name} missing {reference}"
        );
    }
    features(&document(docs, "features.md")?, plan, &coverage, report)?;
    services(
        &document(docs, "providers.md")?,
        &root.join(CATALOG),
        plan,
        &coverage,
        report,
    )?;
    changes(
        &document(docs, "recommendations.md")?,
        plan,
        &coverage,
        report,
    )?;
    Ok(())
}
