//! Conversation counts use the existing read worker and cancellation ticket.
//! Only a projection for the selected profile and unfiltered range is eligible
//! for display. Labels stay local and are never added to a public snapshot.
use super::{App, Paths, Report, Section, Selection, Source, Store, analytics::Range, view::Rows};
use coderim_presentation::{Bar, Chart, count};
use coderim_storage::conversation::{Chart as Counts, Snapshot, Traits};
use std::path::{Path, PathBuf};

impl Paths {
    pub(super) fn conversation_root(&self, source: Source) -> &Path {
        match source {
            Source::Codex => &self.codex,
            Source::Claude => &self.claude,
        }
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct Scope {
    root: PathBuf,
    source: Source,
    days: usize,
    agents: bool,
    session: Option<String>,
}

impl Scope {
    pub(super) fn prepare(&self, db: &mut Store) {
        db.select_conversation_profile(&self.root);
    }

    pub(super) fn load(self, db: &Store, now: &jiff::Zoned, report: &Report) -> Option<Projection> {
        let (version, data) = if let Some(session) = &self.session {
            if report.session.as_ref()?.key != *session {
                return None;
            }
            let traits = db
                .conversation_traits(now, self.days, self.agents, session)
                .ok()?;
            (traits.version, Data::Selected(traits))
        } else {
            let snapshot = db.conversation(now, self.days, self.agents).ok()?;
            (snapshot.version, Data::Overview(Box::new(snapshot)))
        };
        (version == report.data.version).then_some(Projection { scope: self, data })
    }
}

pub(super) struct Projection {
    scope: Scope,
    data: Data,
}

enum Data {
    Overview(Box<Snapshot>),
    Selected(Traits),
}

pub(super) struct Analysis {
    pub report: Report,
    pub lists: super::usage::ListIndex,
    pub activity: Option<Projection>,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Metric {
    Messages,
    Tools,
    Skills,
}

impl Metric {
    fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Messages => ("보낸 메시지 · 모델별", "Messages by model", "messages"),
            Self::Tools => ("도구 호출", "Tool calls", "tools"),
            Self::Skills => ("스킬 사용", "Skill uses", "skills"),
        }
    }

    fn chart(self, data: &Snapshot) -> &Counts {
        match self {
            Self::Messages => &data.messages,
            Self::Tools => &data.tools,
            Self::Skills => &data.skills,
        }
    }
}

#[derive(Default)]
pub(super) struct Conversation {
    pub data: Option<Projection>,
    metric: Option<Metric>,
    day: Option<usize>,
    series: Option<usize>,
}

fn filtered(selection: &Selection) -> bool {
    selection.model.is_some()
        || selection.project.is_some()
        || selection.session.is_some()
        || selection.bucket.is_some()
        || !selection.search.trim().is_empty()
}

impl Conversation {
    pub fn invalidate(&mut self) {
        self.data = None;
        self.day = None;
        self.series = None;
    }
}

impl App {
    pub(super) fn conversation_scope(&self) -> Option<Scope> {
        let id = self.source.as_str();
        if self.section != Section::Usage
            || !self.prefs.show_detail
            || self.prefs.privacy
            || self.clear_pending(id)
            || !self.prefs.collects(id)
            || self.prefs.monitors.get(id)?.paused
            || !self.services.contains_key(id)
            || self.selection.model.is_some()
            || self.selection.bucket.is_some()
            || self.selection.project.is_some()
            || !self.selection.search.trim().is_empty()
            || self.selection.session.is_some() && !self.prefs.show_sessions
        {
            return None;
        }
        let days = match self.selection.range {
            Range::Seven => 7,
            Range::Thirty => 30,
            _ => return None,
        };
        let root = self
            .observed_paths(self.source)?
            .conversation_root(self.source)
            .to_owned();
        Some(Scope {
            root,
            source: self.source,
            days,
            agents: self.prefs.show_agents,
            session: self.selection.session.clone(),
        })
    }

    pub(super) fn visible_conversation(&self) -> Option<&Snapshot> {
        let data = self.conversation.data.as_ref()?;
        if self.conversation_scope()? != data.scope {
            return None;
        }
        match &data.data {
            Data::Overview(snapshot) => Some(snapshot),
            Data::Selected(_) => None,
        }
    }

    pub(super) fn conversation_action(&mut self, arg: &str) {
        let Some(data) = self.visible_conversation() else {
            return;
        };
        let metric = match arg {
            "tokens" => None,
            "clear-day" => {
                self.conversation.day = None;
                return;
            }
            "messages" => Some(Metric::Messages),
            "tools" => Some(Metric::Tools),
            "skills" => Some(Metric::Skills),
            _ => {
                let Some(metric) = self.conversation.metric else {
                    return;
                };
                let Some((action, index)) = arg.split_once('/') else {
                    return;
                };
                let Ok(index) = index.parse::<usize>() else {
                    return;
                };
                match action {
                    "day" if index < data.days.len() => {
                        self.conversation.day =
                            (self.conversation.day != Some(index)).then_some(index);
                    }
                    "series" if index < metric.chart(data).series.len() => {
                        self.conversation.series =
                            (self.conversation.series != Some(index)).then_some(index);
                    }
                    _ => {}
                }
                return;
            }
        };
        self.conversation.metric = metric;
        self.conversation.day = None;
        self.conversation.series = None;
    }

    fn series_label<'a>(&self, label: Option<&'a str>) -> &'a str {
        match label {
            None => self.text("기타", "Other"),
            Some("Unknown") => self.text("알 수 없음", "Unknown"),
            Some(value) => value,
        }
    }

    pub(super) fn conversation_chart(&self) -> Option<Chart> {
        let data = self.visible_conversation()?;
        let entry = &self.conversation;
        let metric = entry.metric?;
        let chart = metric.chart(data);
        let picked = entry.series.and_then(|i| chart.series.get(i));
        let values = picked.unwrap_or(&chart.all);
        let (ko, en, _) = metric.info();
        let name = super::contract::provider(self.source.as_str())?.display_name();
        let mut title = format!(
            "{name} · {} · {}",
            self.text(ko, en),
            count(values.total, false)
        );
        if let Some(selected) = picked {
            title += &format!(" · {}", self.series_label(selected.label.as_deref()));
        }
        let bars = data
            .days
            .iter()
            .enumerate()
            .map(|(i, day)| {
                let value = values.counts[i];
                let mut detail = format!("{day} · {} {}", self.text(ko, en), count(value, false));
                if picked.is_none() {
                    for item in chart.series.iter().filter(|s| s.counts[i] > 0) {
                        detail += &format!(
                            " · {} {}",
                            self.series_label(item.label.as_deref()),
                            count(item.counts[i], false)
                        );
                    }
                }
                Bar {
                    label: day.to_string(),
                    value,
                    detail,
                    action: Some(format!("conversation/day/{i}")),
                }
            })
            .collect();
        Some(Chart { title, bars })
    }

    fn turn_rows(&self, rows: &mut Rows, traits: &Traits) {
        if traits.models.is_empty() {
            return;
        }
        rows.info(
            "선택한 세션의 응답",
            "Selected session turns",
            self.text(
                "현재 프로필에서 각 항목이 기록된 응답만 집계합니다.",
                "Shares use only turns with that field recorded in the selected profile.",
            ),
        );
        for (items, ko, en) in [
            (&traits.models, "응답 모델", "Turn model"),
            (&traits.efforts, "추론 강도", "Reasoning"),
            (&traits.speeds, "속도", "Speed"),
        ] {
            let total = items.iter().map(|v| v.turns).sum::<i64>();
            for item in items {
                let original = self.series_label(item.label.as_deref());
                let label = if self.prefs.ko && en != "Turn model" {
                    match original {
                        "Extra High" => "매우 높음",
                        "High" => "높음",
                        "Medium" => "중간",
                        "Low" => "낮음",
                        "Fast" => "빠름",
                        "Standard" => "표준",
                        _ => original,
                    }
                } else {
                    original
                };
                let detail = format!(
                    "{label} · {} / {} · {:.1}%",
                    count(item.turns, false),
                    count(total, false),
                    item.turns as f64 * 100. / total as f64
                );
                rows.info(ko, en, detail);
            }
        }
    }

    pub(super) fn conversation_rows(&self, rows: &mut Rows) {
        if !matches!(self.selection.range, Range::Seven | Range::Thirty)
            || self.prefs.privacy
            || !self.prefs.show_detail
            || !self
                .prefs
                .monitors
                .get(self.source.as_str())
                .is_some_and(|m| !m.paused)
        {
            return;
        }
        if filtered(&self.selection) {
            if let Some(projection) = &self.conversation.data
                && self.conversation_scope().as_ref() == Some(&projection.scope)
                && let Data::Selected(traits) = &projection.data
            {
                self.turn_rows(rows, traits);
            }
            rows.info(
                "메시지 · 도구 · 스킬",
                "Messages, tools and skills",
                self.text(
                    "토큰 필터를 지우면 선택한 프로필의 활동 차트가 나타납니다.",
                    "Clear token filters to view activity for the selected profile.",
                ),
            );
            return;
        }
        let Some(data) = self.visible_conversation() else {
            return;
        };
        let entry = &self.conversation;
        let scope = if self.prefs.show_agents {
            self.text(
                "선택한 프로필 · 하위 에이전트의 도구 포함",
                "Selected profile · Includes subagent tools",
            )
        } else {
            self.text(
                "선택한 프로필 · 하위 에이전트 제외",
                "Selected profile · Excludes subagents",
            )
        };
        rows.info("대화 활동", "Conversation activity", scope);
        rows.cmd(
            "토큰 차트",
            "Token chart",
            format!(
                "{}{}",
                if entry.metric.is_none() { "✓ " } else { "" },
                self.text("이 기기의 토큰", "Device tokens")
            ),
            "conversation/tokens",
        );
        for metric in [Metric::Messages, Metric::Tools, Metric::Skills] {
            let (ko, en, code) = metric.info();
            let total = metric.chart(data).all.total;
            let selected = if entry.metric == Some(metric) {
                "✓ "
            } else {
                ""
            };
            rows.cmd(
                ko,
                en,
                format!("{selected}{}", count(total, false)),
                format!("conversation/{code}"),
            );
        }
        let Some(metric) = entry.metric else {
            return;
        };
        let chart = metric.chart(data);
        if chart.all.total == 0 {
            rows.info(
                "활동 없음",
                "No activity",
                self.text(
                    "이 기간에 기록된 항목이 없습니다.",
                    "No entries in this period.",
                ),
            );
            return;
        }
        if let Some(day) = entry.day.and_then(|i| data.days.get(i)) {
            rows.cmd(
                "선택한 날짜",
                "Selected day",
                day.to_string(),
                "conversation/clear-day",
            );
        }
        for (i, series) in chart.series.iter().enumerate() {
            let name = self.series_label(series.label.as_deref());
            let selected = if entry.series == Some(i) { "✓ " } else { "" };
            let text = if let Some(index) = entry.day {
                format!(
                    "{selected}{} / {}",
                    count(series.counts[index], false),
                    count(series.total, false)
                )
            } else {
                format!(
                    "{selected}{} · {:.1}%",
                    count(series.total, false),
                    series.total as f64 * 100. / chart.all.total as f64
                )
            };
            rows.cmd(name, name, text, format!("conversation/series/{i}"));
        }
    }
}
