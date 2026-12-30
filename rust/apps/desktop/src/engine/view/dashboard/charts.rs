//! All series in a chart share one ranked domain and one interval selection.
//! Cost values stay in integer nanodollars up to the drawing boundary.
use super::*;

/// A query can span dates after the last source check, for instance if
/// collection was turned off last week. Those dates aren't measured zeroes.
fn unchecked(provider: &Provider, bucket: &analytics::Bucket) -> bool {
    provider
        .local_usage
        .as_ref()
        .and_then(|l| l.updated_at)
        .is_none_or(|checked| checked.as_millisecond() < bucket.start_ms)
}

fn missing_interval(report: &Report, provider: &Provider) -> bool {
    report.data.usage.total() == 0
        && report.selection.bucket.as_ref().is_some_and(|key| {
            report.data.partial
                || report.stats.unavailable > 0
                || report
                    .buckets
                    .iter()
                    .any(|b| &b.label == key && unchecked(provider, b))
        })
}

impl App {
    /// Use the same local projection as Today. Analytics may describe a
    /// different range, a search or a model even after returning to Overview.
    pub(super) fn recent_week(&self, provider: &Provider, now: Timestamp) -> Option<Block> {
        use jiff::ToSpan;

        let id = &provider.id;
        let local = provider.local_usage.as_ref()?;
        let history = provider.history.as_ref()?;
        // An incomplete history can still contain measured days. Use the
        // flags accepted with this exact device projection. A filtered
        // analytics chart may have a different date range or source.
        let partial = match (local.state, local.history_complete, history.state) {
            (State::Ready, Some(true), State::Ready) => [false; 7],
            (State::Ready | State::Partial, Some(false), State::Ready | State::Partial) => {
                let coverage = self.services.get(id)?.coverage_at(history.updated_at)?;
                // A month can start before the 30-day history. Its first
                // day may be missing without affecting these seven dates.
                if !coverage.periods[Period::AllTime as usize] {
                    return None;
                }
                coverage.week?
            }
            _ => return None,
        };
        if !self.prefs.collects(id)
            || self.prefs.monitors.get(id).is_some_and(|m| m.paused)
            || self.failed.contains(id)
            || self.clear_pending(id)
            || self.missing_sources(id)
            || local.stale
            || history.updated_at != local.periods_as_of
            || history.time_zone_identifier != local.time_zone_identifier
            || history.time_zone_identifier != self.zone.iana_name().unwrap_or("UTC")
        {
            return None;
        }
        let days = history.days.last_chunk::<7>()?;
        let reading = self.local_period(provider, Period::Today, now);
        match reading {
            Some(today) if days[6].tokens == today.total() => {}
            None if days[6].tokens == 0
                && partial[6]
                && local.totals.get(&Period::Today)?.total() == 0 => {}
            _ => return None,
        }
        let today = self.zone.to_datetime(now).date();
        let mut total = 0_i64;
        let mut points = Vec::with_capacity(7);
        for (i, day) in days.iter().enumerate() {
            // Calendar days can contain 23 or 25 hours. Require the local
            // boundary of each date, never a fixed offset from today.
            let date = today.checked_sub((6 - i as i64).days()).ok()?;
            if day.tokens < 0 || day.date != date.to_zoned(self.zone.clone()).ok()?.timestamp() {
                return None;
            }
            total = total.checked_add(day.tokens)?;
            let full = date.strftime(self.text("%Y년 %-m월 %-d일", "%B %-d, %Y"));
            let known = day.tokens != 0 || !partial[i];
            let description = if known {
                let exact = count(day.tokens, false);
                let mut label = if self.prefs.ko {
                    format!("{full} · 이 Mac에서 {exact} 토큰")
                } else {
                    format!("{full} · {exact} tokens on this Mac")
                };
                if partial[i] {
                    label.push_str(self.text(" · 일부 기록", " · Partial history"));
                }
                label
            } else {
                format!(
                    "{full} · {}",
                    self.text("확인된 토큰 없음", "No verified tokens")
                )
            };
            points.push(Point {
                axis: date
                    .strftime(self.text("%-m월 %-d일", "%b %-d"))
                    .to_string(),
                description,
                values: known.then(|| vec![i128::from(day.tokens)]),
                partial: partial[i],
                action: None,
                selected: false,
            });
        }
        if total == 0
            || total > history.total_tokens
            || history
                .days
                .iter()
                .try_fold(0_i64, |sum, d| sum.checked_add(d.tokens))?
                != history.total_tokens
        {
            return None;
        }
        let title = self.text("최근 7일", "Last 7 days");
        let mut subtitle = self
            .text("이 Mac의 일별 토큰", "Daily tokens on this Mac")
            .to_owned();
        if points.iter().any(|p| p.partial && p.values.is_some()) {
            subtitle.push_str(self.text("   ● 일부 집계", "   ● Partial"));
        }
        if points.iter().any(|p| p.values.is_none()) {
            subtitle.push_str(self.text("   — 미확인", "   — Unknown"));
        }
        let mut week = block(title, &subtitle, false);
        week.content.push(Item::Chart(Chart {
            title: format!("{title} · {subtitle}"),
            style: PlotStyle::Stacked,
            points,
            series: vec![Series {
                title: self.text("토큰", "Tokens").into(),
                count: total,
                share: None,
                tint: 0,
                action: None,
                selected: false,
            }],
            unit: Unit::Tokens,
            scope: self.chart_scope(("overview", days[0].date)),
        }));
        Some(week)
    }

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

    fn model_name(&self, id: &str) -> String {
        if id == "unknown" {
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
            for key in report.model_order.iter().take(5) {
                let index = models.iter().position(|g| g.key == *key);
                let amount = index.map_or(0, |n| models[n].usage.total());
                leading = leading.saturating_add(amount);
                let action = index
                    .filter(|_| key != "unknown" && self.selection.model.is_none())
                    .map(|i| cmd(format!("usage/pick/model/{i}/{}", self.usage.generation)));
                add(self.model_name(key), amount, action);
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

    pub(super) fn axis_label(&self, bucket: &analytics::Bucket) -> String {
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
            return self.api_estimate_label();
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

    fn usage_chart(&self, report: &Report, style: PlotStyle, provider: &Provider) -> Chart {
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
                let partial = b.partial || report.stats.unavailable > 0 || unchecked(provider, b);
                let values = if partial && b.tokens == 0 {
                    text += self.text("확인된 토큰 없음", "No verified tokens");
                    None
                } else if priced {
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
                if partial {
                    text += self.text(" · 일부 기록", " · Partial history");
                }
                Point {
                    axis: self.axis_label(b),
                    description: text,
                    values,
                    partial: partial || priced && b.excluded_tokens > 0,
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

    fn comparison_text(&self, report: &Report, provider: &Provider) -> String {
        let mut pieces = Vec::new();
        // through_ms is when the database was queried. It can be much newer
        // than the last source check, especially when collection is off.
        if self.prefs.show_time
            && let Some(checked) = provider.local_usage.as_ref().and_then(|l| l.updated_at)
            && checked.as_millisecond() <= report.through_ms
        {
            pieces.push(format!(
                "{} {}",
                self.text("확인", "Checked"),
                self.time(Some(checked))
            ));
        }
        if let Some(change) = self.comparable_change(report, provider) {
            let change_text = analysis::change(change);
            let text = if self.prefs.ko {
                format!("직전 같은 시각 대비 {change_text}")
            } else {
                format!("{change_text} vs. same time last period")
            };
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
            return;
        }
        if parts.len() == 1 {
            card.card = false;
            card.subtitle.clear();
            card.content.push(Item::Legend(parts));
        } else {
            card.content.push(Item::Share(parts));
        }
        page.sections.push(card);
    }

    fn token_filters(&self, report: &Report) -> Option<Item> {
        let selected = &report.selection;
        let mut labels = Vec::new();
        if let Some(model) = &selected.model {
            labels.push(model.clone());
        }
        if let Some(name) = &report.data.selected_project {
            labels.push(name.clone());
        }
        if let Some(session) = &report.session {
            labels.push(self.group_name(session, Dimension::Session));
        }
        if !selected.search.is_empty() {
            labels.push(format!("“{}”", selected.search));
        }
        (!labels.is_empty() || selected.project.is_some() || selected.session.is_some()).then(
            || {
                Item::Row(Row {
                    title: self.text("필터 지우기", "Reset filters").into(),
                    detail: labels.join(" · "),
                    action: Some(cmd("reset-filter")),
                })
            },
        )
    }

    fn interval_row(&self, report: &Report, provider: &Provider) -> Option<Item> {
        let key = report.selection.bucket.as_ref()?;
        let amount = if missing_interval(report, provider) {
            self.text("확인된 토큰 없음", "No verified tokens").into()
        } else {
            let mut amount = format!(
                "{} {}",
                count(report.data.usage.total(), false),
                self.text("토큰", "tokens")
            );
            if report.data.partial || report.stats.unavailable > 0 {
                amount.push_str(self.text(" · 일부 기록", " · partial history"));
            }
            amount
        };
        Some(Item::Row(Row {
            title: format!("{key} · {amount}"),
            detail: self.text("구간 선택 해제", "Clear interval").into(),
            action: Some(cmd("usage/clear-date")),
        }))
    }

    fn chart_contents(
        &self,
        card: &mut Block,
        report: &Report,
        detail: bool,
        provider: &Provider,
        interval: Option<Item>,
    ) {
        let mut metric =
            self.usage_metric(self.text("토큰", "Tokens"), Some(report.chart_tokens), None);
        if detail {
            metric.compact = false;
        }
        card.content.push(Item::Metric(metric));
        let chart = self.usage_chart(report, PlotStyle::Stacked, provider);
        let legend = chart.series.clone();
        card.content.push(Item::Chart(chart));
        if detail && self.source == Source::Codex && self.prefs.show_cost {
            card.content.push(field(
                self.api_estimate_label(),
                self.estimated_cost(&report.chart_cost),
            ));
            if report.chart_cost.subtotal.is_some() {
                card.content.push(Item::Chart(self.usage_chart(
                    report,
                    PlotStyle::Cost,
                    provider,
                )));
            }
            if report.chart_cost.excluded_tokens > 0 {
                let mut note = format!(
                    "{} · {} {}",
                    self.text(
                        "단가 미확인으로 추정액에서 제외",
                        "Excluded from the estimate due to missing prices"
                    ),
                    count(report.chart_cost.excluded_tokens, false),
                    self.text("토큰", "tokens")
                );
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
                card.content.push(Item::Warning(note));
            }
        }
        card.content.extend(interval);
        let comparison = self.comparison_text(report, provider);
        if !comparison.is_empty() {
            card.content.push(Item::Text(comparison));
        }
        if report.data.usage.total() > 0 {
            card.content.push(Item::Legend(legend));
        } else if self.source == Source::Codex && self.prefs.show_images && report.data.images > 0 {
            // Images can have a timestamp before the first token event.
            card.content.push(field(
                self.text("선택 구간의 세션 이미지", "Session images in selection"),
                count(report.data.images, false),
            ));
        }
        if self.prefs.cached && report.data.usage.input > 0 {
            let hit = report.data.usage.cached as f64 * 100. / report.data.usage.input as f64;
            card.content.push(Item::Text(format!(
                "{} {hit:.1}%",
                self.text("입력 중 캐시 비율", "Cache hit rate within input")
            )));
        }
        if report.selection.bucket.is_some() || detail {
            self.model_table(card, report, provider);
        }
    }

    fn detail_breakdown(&self, page: &mut UsagePage, report: &Report, provider: &Provider) {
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
            self.show_cost(
                &mut rows,
                report,
                self.comparable_change(report, provider).is_some(),
            );
            panel.content.extend(rows.list.into_iter().map(Item::Row));
        }
        page.sections.push(panel);
    }

    fn activity_cards(&self, page: &mut UsagePage) {
        if !matches!(self.selection.range, Range::Seven | Range::Thirty) {
            return;
        }
        if let Some(snapshot) = self.visible_conversation() {
            for (key, ko, en, graph) in [
                ("tools", "도구 활동", "Tool activity", &snapshot.tools),
                ("skills", "스킬", "Skills", &snapshot.skills),
                ("messages", "메시지", "Messages", &snapshot.messages),
            ] {
                if graph.all.total == 0 {
                    continue;
                }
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
                    unit,
                    Some(amount(selected.map_or(&graph.all, |i| &graph.series[i]))),
                    None,
                );
                total.note = [
                    day.map(|i| snapshot.days[i].to_string()),
                    selected.map(|i| series[i].title.clone()),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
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
        } else if self.selection.model.is_some()
            || self.selection.bucket.is_some()
            || self.selection.project.is_some()
            || self.selection.session.is_some()
            || !self.selection.search.is_empty()
        {
            let mut panel = block(
                self.text("메시지 · 도구 · 스킬", "Messages, tools and skills"),
                self.text("현재 프로필", "Current profile"),
                false,
            );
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
            page.sections.push(panel);
        }
    }

    pub(super) fn analytics_page(
        &self,
        page: &mut UsagePage,
        provider: &Provider,
        detail: Option<Detail>,
        now: Timestamp,
    ) {
        let mut card = block(
            self.text("기간 합계", "Period total"),
            self.report_scope(),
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
            let empty = report.chart_tokens == 0;
            let notice = self.chart_notice(report);
            self.local_guidance(
                &mut card,
                provider,
                empty
                    && report.stats.events == 0
                    && !list
                    && !searching_sessions
                    && notice.is_none(),
            );
            // Keep the reason with the totals, including a collapsed list.
            card.content.extend(notice);
            // The selected interval still filters a collapsed list. Keep the
            // date and its clear action next to the first affected result.
            let mut interval = self.interval_row(report, provider);
            if list || searching_sessions || empty {
                card.content.extend(interval.take());
            }
            if list || searching_sessions {
                let projects = detail == Some(Detail::Projects);
                let mut panel = if projects {
                    self.project_table(report, true)
                } else {
                    self.session_table(page, report, detail)
                };
                panel.controls.push(card.controls.remove(0));
                if let Some(filters) = self.token_filters(report) {
                    panel.content.insert(0, filters);
                }
                // Keep stale and disabled notices above the first result,
                // including when the chart disclosure stays closed.
                panel.content.splice(..0, card.content.drain(..));
                let expanded = self.usage.current.show_analysis;
                if list {
                    panel.content.push(Item::Disclosure(Choice::command(
                        self.text("사용량 분석", "Usage analytics"),
                        "usage/show-analysis",
                        expanded,
                    )));
                }
                page.sections.push(panel);
                if list && !expanded {
                    if !projects {
                        self.older_chats(page);
                    }
                    return;
                }
            } else {
                card.content.extend(self.token_filters(report));
            }
            if empty {
                // Keep the date filter available to recover from an empty
                // range. Grouping and interval menus only affect a chart.
                card.controls
                    .truncate(usize::from(!list && !searching_sessions));
            }
            if empty && report.stats.events > 0 && !report.chart_partial {
                card.content.push(Item::Text(
                    if report.stats.unavailable > 0
                        || report
                            .buckets
                            .first()
                            .is_some_and(|b| unchecked(provider, b))
                    {
                        self.text(
                            "이 기간에 확인된 토큰 기록이 없습니다.",
                            "No verified token records for this period.",
                        )
                    } else if !report.selection.search.is_empty() {
                        self.text(
                            "일치하는 사용량이 없습니다. 검색어를 지우거나 기간을 변경하세요.",
                            "No matching usage. Clear the search or change the date range.",
                        )
                    } else if report.selection.range == Range::All {
                        self.text(
                            "선택한 조건에 맞는 토큰 기록이 없습니다.",
                            "No recorded tokens match this selection.",
                        )
                    } else {
                        self.text(
                            "이 기간에 기록된 토큰이 없습니다. 다른 기간을 선택하세요.",
                            "No tokens recorded for this period. Try another date range.",
                        )
                    }
                    .into(),
                ));
            } else if empty && list && report.stats.events == 0 {
                card.content.push(Item::Text(
                    self.text(
                        "기기에 토큰이 기록되면 사용량 차트가 표시됩니다.",
                        "Usage charts appear once tokens are recorded on this Mac.",
                    )
                    .into(),
                ));
            } else if !empty {
                self.chart_contents(&mut card, report, detail.is_some(), provider, interval);
            }
            if !card.content.is_empty() || !card.controls.is_empty() {
                page.sections.push(card);
            }
            // Keep the revealed chart immediately below its disclosure.
            // A long set of index-only chats can otherwise separate them.
            if detail == Some(Detail::Sessions) || searching_sessions {
                self.older_chats(page);
            }
            if empty {
                if self.prefs.show_sessions && !list && !searching_sessions {
                    self.older_chats(page);
                }
                if detail.is_none() && report.stats.events > 0 && self.search.is_empty() {
                    self.calendar_table(page, provider, now);
                }
                // Activity can exist before a session writes its first token
                // event. Preserve those observations even on an empty chart.
                if (detail.is_none() || detail == Some(Detail::Session))
                    && self.has_conversation_activity()
                {
                    self.activity_cards(page);
                }
                return;
            }
            if report.selection.bucket.is_some() && report.data.usage.total() == 0 {
                // The chart still shows the selected interval and the full
                // range. Period-wide model counts would mislabel an idle day.
                if detail.is_none() {
                    self.calendar_table(page, provider, now);
                }
                return;
            }
            if detail.is_some() || report.selection.bucket.is_some() {
                self.detail_breakdown(page, report, provider);
            }
            if detail.is_none() && self.prefs.show_agents {
                self.role_chart(page, report);
            }
            if self.prefs.show_sessions && !list && !searching_sessions {
                page.sections.push(self.session_table(page, report, detail));
                self.older_chats(page);
            }
            if self.prefs.show_projects
                && !list
                && !matches!(
                    detail,
                    Some(Detail::Session | Detail::Sessions | Detail::Project)
                )
            {
                page.sections.push(self.project_table(report, false));
            }
            if detail.is_none() || detail == Some(Detail::Session) {
                self.activity_cards(page);
            }
            if detail.is_none() {
                self.calendar_table(page, provider, now);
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
                let graph = self.usage_chart(report, PlotStyle::Lines, provider);
                let series = graph.series.clone();
                panel.content.push(Item::Chart(graph));
                panel.content.push(Item::Legend(series));
                self.model_table(&mut panel, report, provider);
                page.sections.push(panel);
            }
        } else {
            card.controls.truncate(1);
            self.local_guidance(&mut card, provider, true);
            page.sections.push(card);
            if self.prefs.show_sessions {
                self.older_chats(page);
            }
        }
    }
}
