//! Local analytics and scoped comparisons for both native settings views.
use super::*;

use coderim_storage::Group;

pub(super) fn change(diff: &analytics::Comparison) -> String {
    let sign = if diff.change > 0 { "+" } else { "" };
    let mut text = format!("{sign}{}", count(diff.change, false));
    if let Some(percent) = diff.percentage {
        text.push_str(&format!(" ({sign}{percent:.1}%)"));
    }
    text
}

#[test]
fn usage_dashboard_comparison_keeps_sign_and_all_digits() {
    let compare = |now, before| change(&analytics::Comparison::new(now, before, false));
    assert_eq!(compare(1200, 0), "+1,200");
    assert_eq!(compare(1200, 600), "+600 (+100.0%)");
    assert_eq!(compare(12, 12), "0 (0.0%)");
    assert_eq!(compare(0, 0), "0");
    assert_eq!(compare(0, 1200), "−1,200 (-100.0%)");
}

fn span(start: i64, end: i64, ko: bool) -> String {
    let total = end.saturating_sub(start).max(0) / 1000;
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    match (h, m, ko) {
        (0, 0, true) => format!("{s}초"),
        (0, 0, false) => format!("{s}s"),
        (0, _, true) => format!("{m}분 {s}초"),
        (0, _, false) => format!("{m}m {s}s"),
        (_, _, true) => format!("{h}시간 {m}분"),
        (_, _, false) => format!("{h}h {m}m"),
    }
}

impl App {
    fn session_name(&self, g: &Group) -> String {
        if self.prefs.privacy {
            return self.text("선택한 세션", "Selected session").into();
        }
        if g.label != g.key {
            return g.label.clone();
        }
        format!(
            "{} {}",
            self.text("세션", "Session"),
            g.key.chars().take(10).collect::<String>()
        )
    }

    pub(super) fn session_info(&self, group: &Group) -> String {
        let mut parts = Vec::new();
        if self.prefs.show_time {
            parts.push(self.time(Timestamp::from_millisecond(group.latest_ms).ok()));
            parts.push(span(group.earliest_ms, group.latest_ms, self.prefs.ko));
        }
        if self.prefs.show_agents && group.direct_children > 0 {
            parts.push(format!(
                "{} {}",
                self.text("직속 에이전트", "Direct subagents"),
                group.direct_children
            ));
        }
        parts.join(" · ")
    }

    fn analysis_scope(&self, r: &mut Rows, report: &Report) {
        if self.prefs.show_projects
            && !self.prefs.privacy
            && let Some(name) = &report.data.selected_project
        {
            r.info("선택한 프로젝트", "Selected project", name);
        }
        if let Some(model) = &report.selection.model
            && !self.prefs.privacy
        {
            r.info("선택한 모델", "Selected model", model);
        }
        if self.prefs.show_sessions
            && let Some(session) = &report.session
        {
            r.row(self.session_name(session), self.session_info(session), None);
            if self.prefs.show_agents
                && !self.prefs.privacy
                && let Some(parent) = &session.parent_id
            {
                let name = self
                    .activity
                    .current
                    .catalog
                    .iter()
                    .find(|item| {
                        self.source == Source::Codex
                            && item.key == *parent
                            && !item.index_only
                            && !item.title.is_empty()
                    })
                    .map(|item| item.title.clone())
                    .unwrap_or_else(|| parent.chars().take(10).collect());
                r.info("상위 세션", "Parent session", name);
            }
            if self.prefs.show_time {
                r.info(
                    "세션 시작",
                    "Session start",
                    self.time(Timestamp::from_millisecond(session.earliest_ms).ok()),
                );
            }
        }
    }

    pub(super) fn estimated_cost(&self, value: &coderim_domain::pricing::Estimate) -> String {
        let mut amount = value
            .subtotal
            .map(|s| analytics::usd(s.nanos()))
            .unwrap_or_else(|| self.text("가격 미확인", "No pricing").into());
        if value.excluded_tokens > 0 {
            amount.push_str(self.text(" · 부분 합계", " · partial"));
        }
        amount
    }

    pub(super) fn show_cost(&self, r: &mut Rows, report: &Report) {
        let cost = &report.data.cost;
        r.info(
            "API 환산액 · 구독 청구액과 다름",
            "Estimated API cost · excludes subscriptions",
            self.estimated_cost(cost),
        );
        if report.repriced_tokens > 0 {
            let n = count(report.repriced_tokens, false);
            r.info(
                "선택 구간의 환산 기준",
                "Cost for the selected period",
                if self.prefs.ko {
                    format!("다른 날의 정보 누락으로 차트에서 제외한 {n}토큰 포함")
                } else {
                    format!("Includes {n} tokens omitted from the chart due to missing data on other days")
                },
            );
        }
        if cost.excluded_tokens > 0 {
            r.info(
                "가격 미확인 · 제외한 토큰",
                "Tokens excluded from cost",
                count(cost.excluded_tokens, false),
            );
            let names = &cost.excluded_models;
            let mut text = count(names.len() as i64, false);
            if !self.prefs.privacy {
                for name in names.iter().take(5) {
                    text.push_str(" · ");
                    text.push_str(name);
                }
                if names.len() > 5 {
                    text.push_str(" …");
                }
            }
            r.info("환산에서 제외한 모델", "Models excluded from cost", text);
        }
        if let Some(before) = report.prior_nanos
            && let Some(total) = cost.subtotal
        {
            let delta = total.nanos() - before;
            let plus = if delta > 0 { "+" } else { "" };
            let mut text = format!(
                "{} · {plus}{}",
                analytics::usd(before),
                analytics::usd(delta)
            );
            if report.comparison.as_ref().is_some_and(|c| c.incomplete) {
                text.push_str(self.text(" · 기록 불완전", " · incomplete history"));
            }
            r.info(
                "직전 기간의 API 환산액 · 증감",
                "Prior API estimate · change",
                text,
            );
        }
    }

    pub(super) fn report(&self, r: &mut Rows, report: &Report) {
        let data = &report.data;
        let detail = &self.prefs;
        let n = data.usage;
        if report.stats.unavailable > 0 && report.stats.events == 0 {
            r.info(
                "로컬 기록 확인 필요",
                "Local records unavailable",
                self.text(
                    "원본 파일 권한을 확인하고 다시 시도하세요.",
                    "Check access to the source files and retry.",
                ),
            );
            return;
        }
        self.analysis_scope(r, report);
        r.info(
            "선택한 기록 · 총 토큰",
            "Selection · total tokens",
            count(n.total(), false),
        );
        r.info(
            "입력 · 출력",
            "Input · output",
            format!("{} · {}", count(n.input, false), count(n.output, false)),
        );
        if detail.cached {
            r.info(
                "입력에 포함된 캐시",
                "Cached within input",
                count(n.cached, false),
            );
            if n.input > 0 {
                let fraction = 100.0 * n.cached as f64 / n.input as f64;
                r.info(
                    "입력 중 캐시 적중률",
                    "Cache hit rate within input",
                    format!("{fraction:.1}%"),
                );
                if let Some(write) = n.cache_write {
                    r.info(
                        "입력에 포함된 캐시 쓰기",
                        "Cache writes within input",
                        count(write, false),
                    );
                }
            }
        }
        if data.partial {
            r.info(
                "일부 기록",
                "Partial history",
                self.text(
                    "확인한 사용량만 표시합니다.",
                    "Only verified usage is included.",
                ),
            );
        }
        if let Some(diff) = &report.comparison {
            let mut text = change(diff);
            if diff.incomplete {
                text.push_str(self.text(" · 기록 불완전", " · incomplete history"));
            }
            r.info("직전 같은 시각까지 비교", "Change vs same local time", text);
        }
        let priced = self.source == Source::Codex && detail.show_cost;
        if priced {
            self.show_cost(r, report);
        }
        if self.source == Source::Codex && detail.show_images {
            r.info(
                "선택 구간 · 해당 세션 이미지",
                "Session images in selection",
                count(data.images, false),
            );
            r.info(
                "보존된 전체 기록 이미지",
                "Images across all retained sessions",
                count(report.stats.images, false),
            );
        }
        let page_size = 50;
        let page = self
            .detail_page
            .min(data.groups.len().saturating_sub(1) / page_size);
        if page > 0 {
            r.cmd(
                "이전 결과",
                "Previous results",
                format!("{}", page),
                "detail-prev",
            );
        }
        let index = if report.selection.dimension == Dimension::Session
            && self.source == Source::Codex
            && !detail.privacy
        {
            self.activity
                .current
                .catalog
                .iter()
                .filter(|v| !v.index_only)
                .map(|v| (v.key.as_str(), v))
                .collect::<BTreeMap<_, _>>()
        } else {
            BTreeMap::new()
        };
        for (i, g) in data
            .groups
            .iter()
            .enumerate()
            .skip(page * page_size)
            .take(page_size)
        {
            let matched = index.get(g.key.as_str());
            let label = match report.selection.dimension {
                Dimension::Role => match g.key.as_str() {
                    "main" => self.text("대화", "Conversations"),
                    "child" => self.text("하위 에이전트", "Subagents"),
                    _ => self.text("기타", "Other"),
                }
                .to_owned(),
                Dimension::Day => g.label.clone(),
                _ if detail.privacy => format!("{} {}", self.text("항목", "Item"), i + 1),
                Dimension::Project if g.key == "unknown" => {
                    self.text("미지정 프로젝트", "Unknown project").into()
                }
                Dimension::Session if g.key == "unknown" => {
                    self.text("미지정 세션", "Unknown session").into()
                }
                Dimension::Session => {
                    let label = (g.label != g.key)
                        .then_some(g.label.as_str())
                        .or_else(|| matched.map(|item| item.title.as_str()))
                        .filter(|label| !label.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| {
                            format!(
                                "{} {}",
                                self.text("세션", "Session"),
                                g.label.chars().take(10).collect::<String>()
                            )
                        });
                    if detail.show_agents && g.parent_id.is_some() {
                        format!("↳ {label}")
                    } else {
                        label
                    }
                }
                _ => g.label.clone(),
            };
            let share = (100.0 * g.usage.total() as f64 / n.total().max(1) as f64).min(100.);
            let mut text = format!("{} · {share:.1}%", count(g.usage.total(), false));
            if priced {
                text.push_str(" · ");
                text.push_str(&self.estimated_cost(&g.cost));
            }
            if report.selection.dimension == Dimension::Project {
                text.push_str(&format!(
                    " · {} {}",
                    g.sessions,
                    self.text("세션", "sessions")
                ));
            }
            if report.selection.dimension == Dimension::Session {
                let summary = self.session_info(g);
                if !summary.is_empty() {
                    text.push_str(" · ");
                    text.push_str(&summary);
                }
            }
            if let Some(diff) = report.model_changes.get(&g.key) {
                text.push_str(self.text(" · 증감 ", " · Change "));
                text.push_str(&change(diff));
                if diff.incomplete {
                    text.push_str(self.text(" · 기록 불완전", " · incomplete history"));
                }
            }
            if let Some(item) = matched
                && detail.show_agents
            {
                if let Some(effort) = &item.effort {
                    text.push_str(&format!(" · {effort}"));
                }
                if item.fast == Some(true) {
                    text.push_str(self.text(" · 빠른 모드", " · Fast"));
                }
            }
            let action = (g.key != "unknown" && report.selection.dimension != Dimension::Role)
                .then(|| Action::Command(format!("drill/{i}")));
            r.row(label, text, action);
        }
        if (page + 1) * page_size < data.groups.len() {
            r.cmd(
                "다음 결과",
                "Next results",
                format!("{} / {}", page + 1, data.groups.len().div_ceil(page_size)),
                "detail-next",
            );
        }
    }
}
