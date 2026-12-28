//! All series in a chart share one ranked domain and one interval selection.
//! Cost values stay in integer nanodollars up to the drawing boundary.
use super::*;

impl App {
    fn chart_scope(&self, domain: impl std::hash::Hash) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut key = DefaultHasher::new();
        self.source.as_str().hash(&mut key);
        self.notch_scope(self.source.as_str()).hash(&mut key);
        domain.hash(&mut key);
        key.finish()
    }

    fn range_controls(&self, detail: bool) -> Vec<Picker> {
        let range = self.selection.range;
        let mut choices = Vec::new();
        for (key, ko, en, span) in [
            (
                "today",
                "오늘",
                "Today",
                Range::Calendar(LocalPeriod::Today),
            ),
            (
                "week",
                "이번 주",
                "This week",
                Range::Calendar(LocalPeriod::Week),
            ),
            (
                "month",
                "이번 달",
                "This month",
                Range::Calendar(LocalPeriod::Month),
            ),
            ("7", "7일", "7 days", Range::Seven),
            ("30", "30일", "30 days", Range::Thirty),
            ("all", "전체", "All time", Range::All),
        ] {
            if detail || !matches!(span, Range::Calendar(_)) {
                choices.push(Choice::command(
                    self.text(ko, en),
                    format!("usage/range/{key}"),
                    span == range,
                ));
            }
        }
        let mut controls = vec![Picker {
            title: self.text("기간", "Date range").into(),
            choices,
            popup: false,
        }];
        let by_model = self.usage.current.by_model;
        controls.push(Picker {
            title: self.text("그룹", "Group usage").into(),
            popup: true,
            choices: vec![
                Choice::command(
                    self.text("토큰 유형별", "By token type"),
                    "usage/group/tokens",
                    !by_model,
                ),
                Choice::command(
                    self.text("모델별", "By model"),
                    "usage/group/model",
                    by_model,
                ),
            ],
        });
        if range == Range::All {
            let auto = self.selection.intervals == IntervalStyle::Auto;
            controls.push(Picker {
                title: self.text("전체 기간 단위", "All-time intervals").into(),
                popup: true,
                choices: vec![
                    Choice::command(
                        self.text("월별 · 연별", "Month or year"),
                        "usage/interval/calendar",
                        !auto,
                    ),
                    Choice::command(
                        self.text("자동 상세", "Automatic detail"),
                        "usage/interval/auto",
                        auto,
                    ),
                ],
            });
        }
        controls
    }

    fn model_name(&self, id: &str, order: usize) -> String {
        if self.prefs.privacy {
            format!("{} {}", self.text("모델", "Model"), order + 1)
        } else if id == "unknown" {
            self.text("미지정 모델", "Unknown model").into()
        } else {
            id.into()
        }
    }

    fn usage_series(&self, report: &Report, model: bool) -> Vec<Series> {
        let mut parts = Vec::new();
        let n = report.data.usage;
        let mut add = |title: String, value, action| {
            parts.push(Series {
                title,
                count: value,
                share: share(n.total(), value),
                tint: parts.len(),
                action,
                selected: false,
            })
        };
        if model {
            let models = report.groups(Dimension::Model);
            let mut leading = 0_i64;
            for (i, key) in report.model_order.iter().take(5).enumerate() {
                let index = models.iter().position(|g| g.key == *key);
                let amount = index.map_or(0, |n| models[n].usage.total());
                leading = leading.saturating_add(amount);
                let action = index
                    .filter(|_| {
                        key != "unknown" && !self.prefs.privacy && self.selection.model.is_none()
                    })
                    .map(|i| cmd(format!("usage/pick/model/{i}/{}", self.usage.generation)));
                add(self.model_name(key, i), amount, action);
            }
            if report.model_order.len() > 5 {
                add(
                    self.text("기타 모델", "Other models").into(),
                    n.total().saturating_sub(leading),
                    None,
                );
            }
        } else {
            if self.prefs.cached {
                add(
                    self.text("비캐시 입력", "Uncached input").into(),
                    n.input.saturating_sub(n.cached),
                    None,
                );
                add(
                    self.text("캐시 입력", "Cached input").into(),
                    n.cached,
                    None,
                );
            } else {
                add(self.text("입력", "Input").into(), n.input, None);
            }
            add(self.text("출력", "Output").into(), n.output, None);
        }
        parts
    }

    fn axis_label(&self, bucket: &analytics::Bucket) -> String {
        let Ok(stamp) = Timestamp::from_millisecond(bucket.start_ms) else {
            return bucket.label.clone();
        };
        let start = stamp.to_zoned(self.zone.clone());
        match bucket.grain {
            Grain::Hour => start.strftime("%H:%M").to_string(),
            Grain::Day => start
                .strftime(self.text("%-m월 %-d일", "%b %-d"))
                .to_string(),
            Grain::Month => start.strftime(self.text("%Y.%-m", "%b %Y")).to_string(),
            Grain::Year => start.strftime("%Y").to_string(),
        }
    }

    fn chart_title(&self, grain: Grain, style: PlotStyle) -> &'static str {
        if style == PlotStyle::Cost {
            return self.text("API 환산액", "Estimated API cost");
        }
        if style == PlotStyle::Lines {
            return self.text("모델별 토큰", "Tokens by model");
        }
        match grain {
            Grain::Hour => self.text("시간별 토큰", "Hourly token usage"),
            Grain::Day => self.text("일별 토큰", "Daily token usage"),
            Grain::Month => self.text("월별 토큰", "Monthly token usage"),
            Grain::Year => self.text("연별 토큰", "Yearly token usage"),
        }
    }

    fn usage_chart(&self, report: &Report, style: PlotStyle) -> Chart {
        let model = style == PlotStyle::Lines || self.usage.current.by_model;
        let priced = style == PlotStyle::Cost;
        let series = if priced {
            vec![]
        } else {
            self.usage_series(report, model)
        };
        let grain = report.buckets.first().map_or(Grain::Day, |b| b.grain);
        let title = self.chart_title(grain, style);
        let points = report
            .buckets
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let mut text = format!("{} · {title} · ", b.label);
                let values = if priced {
                    let value = b.nanos.or((b.tokens == 0).then_some(0));
                    text += &value
                        .map(analytics::usd)
                        .unwrap_or_else(|| self.text("단가 미확인", "No pricing").into());
                    if b.excluded_tokens > 0 {
                        text += &format!(
                            " · {} {}",
                            count(b.excluded_tokens, false),
                            self.text("토큰 제외", "tokens excluded")
                        );
                    }
                    value.map(|amount| vec![amount])
                } else {
                    let segments = if model {
                        report.model_segments(b)
                    } else {
                        b.segments(self.prefs.cached)
                    };
                    text += &format!("{} {}", count(b.tokens, false), self.text("토큰", "tokens"));
                    for (part, value) in series.iter().zip(&segments) {
                        text += &format!(" · {} {}", part.title, count(*value, false));
                    }
                    Some(segments.into_iter().map(i128::from).collect())
                };
                if b.partial {
                    text += self.text(" · 일부 기록", " · Partial history");
                }
                Point {
                    axis: self.axis_label(b),
                    description: text,
                    values,
                    partial: b.partial || priced && b.excluded_tokens > 0,
                    action: Some(cmd(format!("bucket/{i}"))),
                    selected: report.selection.bucket.as_ref() == Some(&b.label),
                }
            })
            .collect();
        Chart {
            title: title.into(),
            style,
            series,
            points,
            unit: if priced { Unit::UsdNanos } else { Unit::Tokens },
            scope: self.chart_scope((
                report.buckets.first().map(|b| b.start_ms),
                grain as u64,
                model,
            )),
        }
    }

    fn comparison_text(&self, report: &Report) -> String {
        let mut pieces = Vec::new();
        if self.prefs.show_time {
            pieces.push(self.time(Timestamp::from_millisecond(report.through_ms).ok()));
        }
        if let Some(change) = &report.comparison {
            let mut text = format!(
                "{} {}",
                self.text("직전 동시간 대비", "vs. previous at the same time"),
                analysis::change(change)
            );
            if change.incomplete {
                text += self.text(
                    " · 잠정치 (기록 불완전)",
                    " · provisional (incomplete history)",
                );
            }
            pieces.push(text);
        }
        pieces.join(" · ")
    }

    fn role_chart(&self, page: &mut UsagePage, report: &Report) {
        let mut card = block(
            self.text("유형별 사용량", "Usage by type"),
            self.text("선택 구간의 토큰 분포", "Where this period’s tokens went"),
            true,
        );
        let mut parts = Vec::new();
        for (key, ko, en, color) in [
            ("main", "대화", "Chats", 0),
            ("child", "하위 에이전트", "Sub-agents", 1),
            ("other", "기타", "Other", 6),
        ] {
            if let Some(group) = report
                .groups(Dimension::Role)
                .iter()
                .find(|g| g.key == key && g.usage.total() > 0)
            {
                parts.push(Series {
                    title: self.text(ko, en).into(),
                    count: group.usage.total(),
                    share: share(report.data.usage.total(), group.usage.total()),
                    tint: color,
                    action: None,
                    selected: false,
                });
            }
        }
        if parts.is_empty() {
            card.content.push(Item::Text(
                self.text("해당 기간에 사용량이 없습니다.", "No usage in this period.")
                    .into(),
            ));
        } else {
            card.content.push(Item::Share(parts));
        }
        page.sections.push(card);
    }

    fn token_filters(&self, card: &mut Block, report: &Report) {
        let selected = &report.selection;
        let mut labels = Vec::new();
        if !self.prefs.privacy {
            if let Some(model) = &selected.model {
                labels.push(model.clone());
            }
            if let Some(name) = &report.data.selected_project {
                labels.push(name.clone());
            }
            if let Some(session) = &report.session {
                labels.push(self.group_name(session, Dimension::Session, 0));
            }
            if !selected.search.is_empty() {
                labels.push(format!("“{}”", selected.search));
            }
        }
        if !labels.is_empty() || selected.project.is_some() || selected.session.is_some() {
            card.content.push(Item::Row(Row {
                title: self.text("필터 지우기", "Reset filters").into(),
                detail: labels.join(" · "),
                action: Some(cmd("reset-filter")),
            }));
        }
    }

    fn chart_contents(&self, card: &mut Block, report: &Report, detail: bool) {
        self.token_filters(card, report);
        let mut metric =
            self.usage_metric(self.text("토큰", "Tokens"), Some(report.chart_tokens), None);
        if detail {
            metric.compact = false;
        }
        if !detail {
            metric.note = self.comparison_text(report);
        }
        card.content.push(Item::Metric(metric));
        let chart = self.usage_chart(report, PlotStyle::Stacked);
        let legend = chart.series.clone();
        card.content.push(Item::Chart(chart));
        if detail && self.source == Source::Codex && self.prefs.show_cost {
            card.content.push(field(
                self.text("API 환산액", "Estimated API cost"),
                self.estimated_cost(&report.chart_cost),
            ));
            card.content
                .push(Item::Chart(self.usage_chart(report, PlotStyle::Cost)));
            if report.chart_cost.excluded_tokens > 0 {
                let mut note = format!(
                    "{} · {} {}",
                    self.text(
                        "빈 구간은 단가 미확인입니다. 전체 기간에서 제외",
                        "Gaps indicate missing prices. Excluded across the full chart"
                    ),
                    count(report.chart_cost.excluded_tokens, false),
                    self.text("토큰", "tokens")
                );
                if !self.prefs.privacy {
                    note += &format!(
                        " · {}",
                        report
                            .chart_cost
                            .excluded_models
                            .iter()
                            .take(5)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                card.content.push(Item::Warning(note));
            }
        }
        if let Some(key) = &report.selection.bucket {
            let amount = count(report.data.usage.total(), false);
            card.content.push(Item::Row(Row {
                title: format!("{key} · {amount} {}", self.text("토큰", "tokens")),
                detail: self.text("선택 해제", "Clear selection").into(),
                action: Some(cmd("usage/clear-date")),
            }));
        }
        if detail {
            let comparison = self.comparison_text(report);
            if !comparison.is_empty() {
                card.content.push(Item::Text(comparison));
            }
        }
        let show_models_first = detail && report.groups(Dimension::Model).len() <= 5;
        if show_models_first {
            self.model_table(card, report);
        }
        if report.selection.bucket.is_none() {
            card.content.push(Item::Text(
                self.text("전체 토큰 중 비중", "Share of tokens").into(),
            ));
        }
        card.content.push(Item::Legend(legend));
        if self.prefs.cached && report.data.usage.input > 0 {
            let hit = report.data.usage.cached as f64 * 100. / report.data.usage.input as f64;
            card.content.push(Item::Text(format!(
                "{} {hit:.1}%",
                self.text("입력 중 캐시 비율", "Cache hit rate within input")
            )));
        }
        if report.chart_partial {
            card.content.push(Item::Warning(
                self.text(
                    "차트 기간의 기록이 일부 누락됐습니다.",
                    "Some usage in the chart range could not be read.",
                )
                .into(),
            ));
        }
        if report.data.partial && report.selection.bucket.is_some() {
            card.content.push(Item::Warning(
                self.text(
                    "선택한 구간은 일부 기록만 포함합니다.",
                    "The selected interval has incomplete records.",
                )
                .into(),
            ));
        }
        if !show_models_first && (report.selection.bucket.is_some() || detail) {
            self.model_table(card, report);
        }
    }

    fn detail_breakdown(&self, page: &mut UsagePage, report: &Report) {
        let n = report.data.usage;
        let mut panel = block(
            self.text("선택한 기록", "Selection"),
            report.selection.bucket.as_deref().unwrap_or(""),
            true,
        );
        panel
            .content
            .push(field(self.text("입력", "Input"), count(n.input, false)));
        if self.prefs.cached {
            panel.content.push(field(
                self.text(
                    "캐시 입력 · 입력에 포함",
                    "Cached input · included in Input",
                ),
                count(n.cached, false),
            ));
            if let Some(write) = n.cache_write {
                panel.content.push(field(
                    self.text(
                        "캐시 쓰기 · 입력에 포함",
                        "Cache writes · included in Input",
                    ),
                    count(write, false),
                ));
            }
        }
        panel
            .content
            .push(field(self.text("출력", "Output"), count(n.output, false)));
        if self.source == Source::Codex && self.prefs.show_images {
            panel.content.push(field(
                self.text("선택 구간의 세션 이미지", "Session images in selection"),
                count(report.data.images, false),
            ));
            panel.content.push(field(
                self.text(
                    "보존된 전체 세션 이미지",
                    "Images across all retained sessions",
                ),
                count(report.stats.images, false),
            ));
        }
        if self.source == Source::Codex && self.prefs.show_cost {
            let mut rows = Rows {
                ko: self.prefs.ko,
                list: vec![],
                form: Default::default(),
            };
            self.show_cost(&mut rows, report);
            panel.content.extend(rows.list.into_iter().map(Item::Row));
        }
        page.sections.push(panel);
    }

    fn activity_cards(&self, page: &mut UsagePage) {
        if !matches!(self.selection.range, Range::Seven | Range::Thirty) || self.prefs.privacy {
            return;
        }
        if let Some(snapshot) = self.visible_conversation() {
            for (key, ko, en, graph) in [
                ("tools", "도구 활동", "Tool activity", &snapshot.tools),
                ("skills", "스킬", "Skills", &snapshot.skills),
                ("messages", "메시지", "Messages", &snapshot.messages),
            ] {
                let title = self.text(ko, en);
                let unit = if key == "messages" {
                    self.text("메시지", "messages")
                } else {
                    self.text("호출", "calls")
                };
                let mut panel = block(
                    title,
                    if self.prefs.show_agents {
                        self.text(
                            "현재 프로필 · 하위 에이전트 도구 포함",
                            "Current profile · Includes subagent tools",
                        )
                    } else {
                        self.text(
                            "현재 프로필 · 하위 에이전트 제외",
                            "Current profile · Excludes subagents",
                        )
                    },
                    true,
                );
                if graph.all.total == 0 {
                    panel.content.push(Item::Text(
                        self.text(
                            "이 기간에 기록된 활동이 없습니다.",
                            "No activity recorded in this period.",
                        )
                        .into(),
                    ));
                    page.sections.push(panel);
                    continue;
                }
                let (picked_day, picked_series) = self
                    .usage
                    .current
                    .activity
                    .get(key)
                    .copied()
                    .unwrap_or_default();
                let day = picked_day.filter(|i| *i < snapshot.days.len());
                let selected = picked_series.filter(|i| *i < graph.series.len());
                let amount = |s: &coderim_storage::conversation::Series| {
                    day.map_or(s.total, |i| s.counts[i])
                };
                let series = graph
                    .series
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let title = match s.label.as_deref() {
                            Some("Unknown") => self.text("미지정", "Unknown"),
                            Some(label) => label,
                            None => self.text("기타", "Other"),
                        };
                        Series {
                            title: title.into(),
                            count: amount(s),
                            share: share(amount(&graph.all), amount(s)),
                            tint: if s.label.is_none() { 6 } else { i },
                            selected: selected == Some(i),
                            action: Some(cmd(format!("usage/activity/{key}/series/{i}"))),
                        }
                    })
                    .collect::<Vec<_>>();
                let mut total = self.usage_metric(
                    title,
                    Some(amount(selected.map_or(&graph.all, |i| &graph.series[i]))),
                    None,
                );
                total.note = day.map_or_else(
                    || unit.to_owned(),
                    |i| format!("{} · {unit}", snapshot.days[i]),
                );
                panel.content.push(Item::Metric(total));
                let points = snapshot
                    .days
                    .iter()
                    .enumerate()
                    .map(|(i, d)| {
                        let quantity = selected.map_or(&graph.all, |j| &graph.series[j]).counts[i];
                        let mut text = format!("{d} · {title} · {} {unit}", count(quantity, false));
                        let values = graph
                            .series
                            .iter()
                            .enumerate()
                            .map(|(j, s)| {
                                if selected.is_some_and(|picked| j != picked) {
                                    return 0;
                                }
                                text += &format!(
                                    " · {} {}",
                                    series[j].title,
                                    count(s.counts[i], false)
                                );
                                i128::from(s.counts[i])
                            })
                            .collect();
                        Point {
                            axis: d.strftime(self.text("%-m월 %-d일", "%b %-d")).to_string(),
                            description: text,
                            values: Some(values),
                            partial: false,
                            action: Some(cmd(format!("usage/activity/{key}/day/{i}"))),
                            selected: day == Some(i),
                        }
                    })
                    .collect();
                panel.content.push(Item::Chart(Chart {
                    title: title.into(),
                    style: PlotStyle::Stacked,
                    points,
                    series: series.clone(),
                    unit: Unit::Events,
                    scope: self.chart_scope((key, snapshot.days.first(), snapshot.days.len())),
                }));
                panel.content.push(Item::Legend(series));
                page.sections.push(panel);
            }
        } else {
            let mut panel = block(
                self.text("메시지 · 도구 · 스킬", "Messages, tools and skills"),
                self.text("현재 프로필", "Current profile"),
                false,
            );
            if self.selection.model.is_some()
                || self.selection.bucket.is_some()
                || self.selection.project.is_some()
                || self.selection.session.is_some()
                || !self.selection.search.is_empty()
            {
                let mut rows = Rows {
                    ko: self.prefs.ko,
                    list: vec![],
                    form: Default::default(),
                };
                self.conversation_rows(&mut rows);
                panel.content.extend(rows.list.into_iter().map(Item::Row));
                panel.content.push(Item::Links(vec![link(
                    self.text("필터 지우기", "Reset filters"),
                    cmd("reset-filter"),
                    "xmark.circle",
                )]));
            } else {
                panel.content.push(Item::Text(
                    if self.conversation_scope().is_none() {
                        self.text(
                            "기기 기록 수집을 다시 시작하면 활동 내역을 볼 수 있습니다.",
                            "Resume local collection to view activity.",
                        )
                    } else {
                        self.text(
                            "확인된 프로필 활동을 표시할 수 없습니다.",
                            "No verified activity is available for this profile.",
                        )
                    }
                    .into(),
                ));
            }
            page.sections.push(panel);
        }
    }

    pub(super) fn analytics_page(
        &self,
        page: &mut UsagePage,
        provider: &Provider,
        detail: Option<Detail>,
    ) {
        let mut card = block(
            self.text("전체 사용량", "Total usage"),
            self.text("이 Mac의 토큰 활동", "Token activity on this Mac"),
            true,
        );
        card.controls = self.range_controls(detail.is_some());
        let unavailable = self
            .analysis
            .as_ref()
            .is_some_and(|r| r.stats.unavailable > 0 && r.stats.events == 0);
        if let Some(report) = self.analysis.as_ref().filter(|_| !unavailable) {
            let list = matches!(detail, Some(Detail::Projects | Detail::Sessions));
            let searching_sessions = !self.search.is_empty()
                && self.usage_search_scope() == coderim_presentation::usage::SearchScope::Sessions
                && self.prefs.show_sessions;
            if list || searching_sessions {
                let mut controls = Block::default();
                controls.controls.push(card.controls.remove(0));
                self.token_filters(&mut controls, report);
                page.sections.push(controls);
                if detail == Some(Detail::Projects) {
                    self.project_table(page, report, true);
                } else {
                    self.session_table(page, report, detail);
                    self.older_chats(page);
                }
                if list {
                    let expanded = self.usage.current.show_analysis;
                    page.sections.push(Block {
                        content: vec![Item::Links(vec![link(
                            if expanded {
                                self.text("분석 접기", "Hide analysis")
                            } else {
                                self.text("분석 펼치기", "Show analysis")
                            },
                            cmd("usage/show-analysis"),
                            if expanded { "chevron.up" } else { "chart.bar" },
                        )])],
                        ..Default::default()
                    });
                    if !expanded {
                        return;
                    }
                }
            }
            if report.chart_tokens == 0 {
                self.token_filters(&mut card, report);
                card.content.push(Item::Text(
                    if report.stats.events > 0 && !report.selection.search.is_empty() {
                        self.text(
                            "일치하는 사용량이 없습니다. 검색어를 지우거나 기간을 변경하세요.",
                            "No matching usage. Clear the search or change the date range.",
                        )
                    } else if report.stats.events == 0 {
                        self.text(
                            "아직 기기 기록이 없습니다. 세션을 시작하고 새로고침하세요.",
                            "No device history yet. Start a session and refresh.",
                        )
                    } else {
                        self.text("해당 기간에 사용량이 없습니다.", "No usage in this period.")
                    }
                    .into(),
                ));
                if report.chart_partial {
                    card.content.push(Item::Warning(
                        self.text(
                            "일부 기록은 읽을 수 없습니다.",
                            "Some usage could not be read.",
                        )
                        .into(),
                    ));
                }
            } else {
                self.chart_contents(&mut card, report, detail.is_some());
            }
            if provider
                .local_usage
                .as_ref()
                .is_some_and(|l| l.stale || l.state == State::Stale)
            {
                card.content.push(Item::Warning(
                    self.text(
                        "마지막으로 확인한 사용량입니다.",
                        "Showing the last available usage.",
                    )
                    .into(),
                ));
            }
            page.sections.push(card);
            if detail.is_some() || report.selection.bucket.is_some() {
                self.detail_breakdown(page, report);
            }
            if detail.is_none() && self.prefs.show_agents {
                self.role_chart(page, report);
            }
            if self.prefs.show_sessions && !list && !searching_sessions {
                self.session_table(page, report, detail);
                self.older_chats(page);
            }
            if self.prefs.show_projects
                && !list
                && !matches!(
                    detail,
                    Some(Detail::Session | Detail::Sessions | Detail::Project)
                )
            {
                self.project_table(page, report, detail == Some(Detail::Projects));
            }
            if detail.is_none() || detail == Some(Detail::Session) {
                self.activity_cards(page);
            }
            if detail.is_none() {
                self.calendar_table(page, provider);
                let mut panel = block(
                    self.text("모델 활동", "Model activity"),
                    self.text("이 Mac의 모델별 토큰 추이", "Tokens by model on this Mac"),
                    true,
                );
                panel.content.push(Item::Metric(self.usage_metric(
                    self.text("사용한 모델", "Models used"),
                    Some(report.model_order.len() as i64),
                    None,
                )));
                if report.chart_tokens > 0 {
                    let graph = self.usage_chart(report, PlotStyle::Lines);
                    let series = graph.series.clone();
                    panel.content.push(Item::Chart(graph));
                    panel.content.push(Item::Legend(series));
                    self.model_table(&mut panel, report);
                }
                page.sections.push(panel);
            }
        } else {
            let message = if page.busy || page.refreshing {
                self.text("사용량 읽는 중…", "Reading usage…")
            } else if unavailable {
                self.text(
                    "원본 기록 접근 권한을 확인하고 다시 시도하세요.",
                    "Check access to the source files and retry.",
                )
            } else {
                self.text(
                    "사용량을 확인할 수 없습니다. 연결을 확인하고 새로고침하세요.",
                    "Usage unavailable. Check the connection and refresh.",
                )
            };
            card.content.push(Item::Text(message.into()));
            page.sections.push(card);
            if self.prefs.show_sessions {
                self.older_chats(page);
            }
        }
    }
}
