use super::*;
use crate::CATALOG;
use serde_json::json;
use std::fmt::Write;
use tempfile::TempDir;

fn fixture() -> TempDir {
    let root = tempfile::tempdir().unwrap();
    let docs = root.path().join(DOCS);
    fs::create_dir_all(docs.join("evidence")).unwrap();
    let mut plan = anchor("milestones");
    let mut acceptance = String::new();
    let mut status = String::from("단계별 검사 58개 중 45개 통과\n## 단계별 상태\n");
    writeln!(status, "| 단계 | 구현 | 환경 | 상태 | 증거와 다음 조치 |").unwrap();
    for (n, categories) in PHASES.iter().enumerate() {
        writeln!(plan, "\n| **M{n} · phase** | work | check |").unwrap();
        writeln!(acceptance, "{}\n## M{n} · phase", anchor(&format!("m{n}"))).unwrap();
        for (i, kind) in categories.chars().enumerate() {
            let (mark, label) = if kind == 'I' {
                ('x', "구현")
            } else {
                (' ', "환경")
            };
            writeln!(acceptance, "- [{mark}] **M{n}.{} {label}** detail", i + 1).unwrap();
        }
        let done = categories.matches('I').count();
        let env = categories.len() - done;
        writeln!(status, "| [M{n} phase](acceptance.md#m{n}) | {done}/{done} | 0/{env} | 대기 | [report](evidence/M{n}.md) |").unwrap();
        fs::write(docs.join(format!("evidence/M{n}.md")), "verified").unwrap();
    }
    writeln!(acceptance, "{}", anchor("final")).unwrap();
    for id in DECISIONS {
        writeln!(acceptance, "- [ ] **{id}** decision").unwrap();
    }
    writeln!(
        status,
        "| **합계** | **45/45** | **0/13** | 대기 | [final](acceptance.md#final) |"
    )
    .unwrap();

    let mut features = String::new();
    let mut coverage = format!("{}\n[plan](plan.md#coverage)\n", anchor("features"));
    writeln!(coverage, "| ID | 기능 | 범위 | 단계 | 구현 | 환경 | 증거 |").unwrap();
    writeln!(plan, "{}", anchor("coverage")).unwrap();
    let evidence = "[report](evidence/M1.md)";
    for n in 2..=8 {
        let ids = (0..74)
            .filter(|i| i % 7 + 2 == n)
            .map(|i| format!("U{:02}", i + 1))
            .collect::<Vec<_>>();
        writeln!(plan, "| M{n} | {} | {} | work |", ids.join(", "), ids.len()).unwrap();
        for id in ids {
            writeln!(features, "| {id} | name | Mac |").unwrap();
            writeln!(
                coverage,
                "| {id} | name | Mac | M{n} | 통과 | 대기 | {evidence} |"
            )
            .unwrap();
        }
    }
    let mut providers = String::new();
    let mut catalog = Vec::new();
    writeln!(plan, "{}", anchor("providers")).unwrap();
    writeln!(
        coverage,
        "{}\n[plan](plan.md#providers)",
        anchor("providers")
    )
    .unwrap();
    writeln!(
        coverage,
        "| ID | 서비스 | 묶음 | 구현 | Mac 네이티브 / 실환경 | Win 네이티브 / 실환경 | 증거 |"
    )
    .unwrap();
    for (index, group) in "ABCDEF".chars().enumerate() {
        let ids = (0..70)
            .filter(|i| i % 6 == index)
            .map(|i| format!("`s{i}`"))
            .collect::<Vec<_>>();
        writeln!(
            plan,
            "| {group} · M6 | {} | {} | work |",
            ids.len(),
            ids.join(", ")
        )
        .unwrap();
        for id in ids {
            writeln!(providers, "| {id} | name |").unwrap();
            writeln!(
                coverage,
                "| {id} | name | {group} | 통과 | 통과 / 대기 | 검증 / 대기 | {evidence} |"
            )
            .unwrap();
            catalog.push(json!({"id": id.trim_matches('`'), "group": group}));
        }
    }
    let file = root.path().join(CATALOG);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, json!(catalog).to_string()).unwrap();

    let mut recommendations = String::new();
    writeln!(plan, "{}", anchor("recommendations")).unwrap();
    writeln!(
        coverage,
        "{}\n[plan](plan.md#recommendations)",
        anchor("changes")
    )
    .unwrap();
    writeln!(coverage, "| ID | 변경 | 단계 | 구현 | 환경 | 증거 |").unwrap();
    for (kind, count) in [('I', 6), ('R', 4), ('F', 5)] {
        for n in 1..=count {
            let id = format!("{kind}{n}");
            if kind == 'I' {
                writeln!(recommendations, "### {id}. change").unwrap();
            } else {
                writeln!(recommendations, "| **{id} · change** | rationale |").unwrap();
            }
            writeln!(plan, "| {id} change | M4 | area | work |").unwrap();
            writeln!(
                coverage,
                "| {id} | change | M4 | 통과 | 대기 | {evidence} |"
            )
            .unwrap();
        }
    }
    for (name, text) in [
        ("acceptance", acceptance),
        ("status", status),
        ("plan", plan),
        ("coverage", coverage),
        ("features", features),
        ("providers", providers),
        ("recommendations", recommendations),
    ] {
        fs::write(docs.join(format!("{name}.md")), text).unwrap();
    }
    root
}

fn change(root: &Path, file: &str, from: &str, to: &str) {
    let path = root.join(DOCS).join(format!("{file}.md"));
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains(from), "missing test pattern: {from}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

#[test]
fn implementation_accepts_pending_environment_and_does_not_count_it() {
    let root = fixture();
    let report = verify(root.path()).unwrap();
    report.require_implementation().unwrap();
    assert_eq!(report.phases.environment.to_string(), "0/13");
    assert_eq!(report.services.environment.to_string(), "0/70");
    assert_eq!(report.platforms.map(|v| v.passed), [70, 0, 0, 0]);
    assert_eq!(report.phases.implementation.to_string(), "45/45");
}

#[test]
fn every_implementation_gate_matters_and_partial_progress_is_reportable() {
    let root = fixture();
    let repo = root.path();
    change(repo, "acceptance", "[x] **M0.1", "[ ] **M0.1");
    change(repo, "status", "4/4", "3/4");
    change(repo, "status", "45/45", "44/45");
    change(repo, "status", "45개 통과", "44개 통과");
    let report = verify(repo).unwrap();
    assert_eq!(report.pending, ["M0.1"]);
    assert!(report.require_implementation().is_err());
    for (from, to, id) in [
        ("Mac | M2 | 통과", "Mac | M2 | 진행", "U01"),
        ("A | 통과", "A | 실패", "s0"),
        ("F5 | change | M4 | 통과", "F5 | change | M4 | 검증", "F5"),
    ] {
        let root = fixture();
        change(root.path(), "coverage", from, to);
        let report = verify(root.path()).unwrap();
        assert_eq!(report.pending, [id]);
        assert!(report.require_implementation().is_err());
    }
}

#[test]
fn stale_counts_category_reassignment_and_broken_links_are_detected() {
    for (file, from, to) in [
        ("status", "45개 통과", "46개 통과"),
        ("status", "4/4", "3/4"),
        ("status", "0/13", "1/13"),
        ("status", "구현 | 환경", "환경 | 구현"),
        ("coverage", "구현 | 환경", "환경 | 구현"),
        ("status", "**합계** | **45/45**", "**합계** ||"),
        ("acceptance", "M8.3 환경", "M8.3 구현"),
        ("acceptance", "M6.6 구현", "M6.4 구현"),
        ("acceptance", "B1", "A4"),
        ("plan", "**M8 ", "**M9 "),
        ("status", "acceptance.md#m2", "acceptance.md#m1"),
        ("status", "evidence/M1.md", "evidence/M4.md"),
        ("coverage", "plan.md#coverage", "plan.md#missing"),
        ("coverage", "[report](evidence/M1.md)", "—"),
        ("coverage", "evidence/M1.md", "evidence/../coverage.md"),
        ("coverage", "evidence/M1.md", "evidence/missing.md"),
        ("coverage", "evidence/M1.md", "evidence/M1.md#missing"),
    ] {
        let root = fixture();
        change(root.path(), file, from, to);
        assert!(
            verify(root.path()).is_err(),
            "accepted invalid {file}: {to}"
        );
    }
}

#[test]
fn repeated_ids_counts_and_group_drift_are_detected_in_each_inventory() {
    for (file, from, to) in [
        ("features", "U01", "U02"),
        ("providers", "`s0`", "`s1`"),
        ("recommendations", "R2", "F2"),
        ("plan", "I2 change", "I1 change"),
        ("plan", "| 11 | work", "| 12 | work"),
        ("coverage", "U01", "U02"),
        ("coverage", "`s0` | name | A", "`s0` | name | F"),
        ("coverage", "통과 / 대기", "통과"),
        ("coverage", "검증 / 대기", "통과 / 알수없음"),
        ("coverage", "I1 | change | M4", "I1 | change | M3"),
    ] {
        let root = fixture();
        change(root.path(), file, from, to);
        assert!(
            verify(root.path()).is_err(),
            "accepted invalid {file}: {to}"
        );
    }
    let root = fixture();
    fs::write(root.path().join(CATALOG), "[]").unwrap();
    assert!(verify(root.path()).is_err());
}
