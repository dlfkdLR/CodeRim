//! WidgetKit consumes a complete timeline instead of maintaining a second
//! freshness, provider, cost or quota implementation in Swift.
use std::sync::atomic::AtomicBool;

use coderim_contracts::{
    Error, History, Limits, LocalUsage, Period, Profile, Provider, Snapshot, State, Timestamp,
    Window, provider,
};
use coderim_presentation::count;
use coderim_presentation::widget::{Page, Route};
use jiff::tz::{Offset, TimeZone};
use serde::{Deserialize, Serialize};

use crate::{Status, cancelled};

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
enum Kind {
    #[serde(rename = "CodexMeterUsageWidget")]
    Overview,
    #[serde(rename = "CodexMeterLimitsWidget")]
    Limits,
    #[serde(rename = "CodexMeterHistoryWidget")]
    History,
    #[serde(rename = "CodexMeterMetricWidget")]
    Metric,
}
#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Family {
    Small,
    Medium,
    Large,
}
#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Metric {
    #[default]
    Automatic,
    TodayTokens,
    TodayCost,
    MonthCost,
    Credits,
}
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    #[default]
    Payload,
    Store,
    Missing,
    AccessDenied,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    kind: Kind,
    family: Family,
    provider: String,
    #[serde(default)]
    metric: Metric,
    now: i64,
    zone: String,
    offset: Option<i32>,
    #[serde(default)]
    ko: bool,
    #[serde(default)]
    source: Source,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Timeline {
    provider: String,
    deep_link: String,
    reload_at: i64,
    entries: Vec<Entry>,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    date: i64,
    state: State,
    updated_at: Option<i64>,
    badge: String,
    mode: &'static str,
    label: String,
    value: String,
    note: String,
    spoken_value: String,
    bars: Vec<f64>,
    chart_label: String,
    chart_dates: Vec<String>,
    history_stale: bool,
    totals: Vec<Total>,
    windows: Vec<Reading>,
    extra_windows: usize,
    extra_label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Reading {
    name: String,
    value: String,
    unit: String,
    detail: String,
    spoken_value: String,
    remaining: Option<f64>,
    reset: Option<i64>,
    reset_label: Option<String>,
    reset_title: &'static str,
    warning: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Total {
    label: String,
    day: Option<String>,
    value: String,
    spoken_value: String,
    cost: Option<String>,
}

impl Options {
    fn deep_link(&self, first: &Entry) -> String {
        let page = match self.kind {
            Kind::Overview if first.mode == "limits" => Page::Limits,
            Kind::Overview => Page::Overview,
            Kind::Limits => Page::Limits,
            Kind::History => Page::History,
            Kind::Metric => match self.metric {
                Metric::TodayTokens | Metric::TodayCost => Page::Today,
                // The legacy metric identifier means rolling 30 days.
                Metric::MonthCost => Page::History,
                Metric::Automatic if first.mode == "tokens" => Page::Today,
                Metric::Automatic | Metric::Credits => Page::Limits,
            },
        };
        Route {
            page,
            provider: self.provider.clone(),
        }
        .url()
    }

    fn validate(&self) -> Result<TimeZone, Status> {
        if self.zone.is_empty()
            || self.zone.len() > 128
            || provider(&self.provider).is_none()
            || (self.kind == Kind::Metric && self.family != Family::Small)
            || (self.kind == Kind::History && self.family == Family::Small)
            || (self.kind != Kind::Metric && self.metric != Metric::Automatic)
        {
            return Err(Status::InvalidRequest);
        }
        // Foundation provides both the zone and current offset. A sandbox
        // without zoneinfo can still use its current local calendar.
        TimeZone::get(&self.zone)
            .ok()
            .or_else(|| {
                self.offset
                    .and_then(|seconds| Offset::from_seconds(seconds).ok())
                    .map(TimeZone::fixed)
            })
            .ok_or(Status::InvalidRequest)
    }

    fn text(&self, ko: &'static str, en: &'static str) -> &'static str {
        if self.ko { ko } else { en }
    }

    fn duration(&self, minutes: i64) -> String {
        let (d, h, m) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
        let hour = self.text("시간", "h");
        let minute = self.text("분", "m");
        if d > 0 {
            format!("{}{} {}{}", d, self.text("일", "d"), h, hour)
        } else if h > 0 {
            format!("{h}{hour} {m}{minute}")
        } else {
            format!("{m}{minute}")
        }
    }
}

fn normalize_utc(zone: &mut String) {
    // Foundation canonicalizes TimeZone(identifier: "UTC") to "GMT".
    // Preserve all named regions, including those currently at offset zero.
    if matches!(
        zone.as_str(),
        "Etc/GMT" | "Etc/UTC" | "GMT" | "GMT+0000" | "UCT" | "Etc/UCT"
    ) {
        *zone = "UTC".into();
    }
}

#[cfg(target_os = "macos")]
fn read_store() -> Result<Snapshot, Error> {
    use std::{
        ffi::{CStr, OsStr},
        os::unix::ffi::OsStrExt,
        path::Path,
    };
    // In the widget sandbox HOME refers to the extension container. Resolve
    // the OS user's home to reach only the single read-only entitled file.
    let mut record = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    let mut storage = vec![0_i8; 65_536];
    // SAFETY: getpwuid_r writes into this call's private record and storage.
    // A successful lookup initializes record and points pw_dir into storage.
    let home = unsafe {
        let rc = libc::getpwuid_r(
            libc::getuid(),
            record.as_mut_ptr(),
            storage.as_mut_ptr(),
            storage.len(),
            &mut found,
        );
        if rc != 0 || found.is_null() {
            return Err(Error::Unavailable);
        }
        let dir = record.assume_init().pw_dir;
        if dir.is_null() {
            return Err(Error::Unavailable);
        }
        OsStr::from_bytes(CStr::from_ptr(dir).to_bytes())
    };
    if !Path::new(home).is_absolute() {
        return Err(Error::Unavailable);
    }
    let path =
        Path::new(home).join("Library/Application Support/CodeRim Preview/Companion/snapshot.json");
    coderim_contracts::read_snapshot(&path, Profile::Mac)
}

#[cfg(not(target_os = "macos"))]
fn read_store() -> Result<Snapshot, Error> {
    Err(Error::Unavailable)
}

pub(super) fn timeline(options: &[u8], body: &[u8], token: &AtomicBool) -> Result<Vec<u8>, Status> {
    let mut request: Options =
        serde_json::from_slice(options).map_err(|_| Status::InvalidRequest)?;
    normalize_utc(&mut request.zone);
    let zone = request.validate()?;
    let provider = provider(&request.provider).ok_or(Status::InvalidRequest)?;
    let result = match request.source {
        Source::Payload => Snapshot::decode(body, Profile::Mac),
        _ if !body.is_empty() => return Err(Status::InvalidRequest),
        Source::Store => read_store(),
        Source::Missing => Err(Error::Missing),
        Source::AccessDenied => Err(Error::Unavailable),
    };
    let (source, missing) = match result {
        Ok(mut data) => {
            data.providers.retain(|p| p.id == request.provider);
            if let Some(row) = data.providers.first_mut() {
                if let Some(local) = &mut row.local_usage {
                    normalize_utc(&mut local.time_zone_identifier);
                }
                if let Some(history) = &mut row.history {
                    normalize_utc(&mut history.time_zone_identifier);
                }
            }
            (data, State::Unavailable)
        }
        Err(Error::Missing) => (Snapshot::default(), State::Unavailable),
        Err(Error::Unsupported) => (Snapshot::default(), State::Unsupported),
        Err(Error::Invalid | Error::Unavailable | Error::Write) => {
            (Snapshot::default(), State::AccessDenied)
        }
    };
    let mut entries = Vec::with_capacity(16);
    for minute in 0..=15 {
        cancelled(token)?;
        let now = request
            .now
            .checked_add(minute * 60)
            .and_then(|t| Timestamp::from_second(t).ok())
            .ok_or(Status::InvalidRequest)?;
        let snapshot = source
            .clone()
            .evaluated_in_zone(Profile::Mac, now, &zone, &request.zone);
        let ctx = Context {
            request: &request,
            now,
            zone: &zone,
        };
        let mut entry = match snapshot.providers.first() {
            Some(row) => ctx.entry(row),
            None => ctx.empty(missing, false),
        };
        entry.date = now.as_second();
        entry.badge = match entry.state {
            State::Stale => request.text("마지막 값", "Last known").into(),
            State::Partial => request.text("일부", "Partial").into(),
            _ => entry
                .updated_at
                .map(|then| {
                    let age = (now.as_second() - then) / 60;
                    if age <= 0 {
                        request.text("지금", "Now").into()
                    } else {
                        format!("{} {}", request.duration(age), request.text("전", "ago"))
                    }
                })
                .unwrap_or_default(),
        };
        entries.push(entry);
    }
    serde_json::to_vec(&Timeline {
        provider: provider.name.clone(),
        // The preview never registers the production URL scheme.
        deep_link: request.deep_link(&entries[0]),
        reload_at: request.now + 300,
        entries,
    })
    .map_err(|_| Status::Failed)
}

struct Context<'a> {
    request: &'a Options,
    now: Timestamp,
    zone: &'a TimeZone,
}

fn compact(tokens: i64) -> String {
    count(tokens, tokens >= 10_000)
}

fn dollars(amount: f64, partial: bool) -> String {
    let qualifier = if partial { "≥" } else { "≈" };
    if amount > 0. && amount < 0.01 {
        format!("{qualifier} ${amount:.4}")
    } else {
        format!("{qualifier} ${amount:.2}")
    }
}

fn short(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(96).collect()
}

fn credit(w: &&Window) -> bool {
    // A remaining request, token or reset is not a credit. Some adapters
    // report credits under a plan-specific ID, and older snapshots contain
    // a named balance with no unit. Never select a spend by currency alone.
    let unit = w.unit.as_deref().unwrap_or("");
    let balance = matches!(w.id.as_str(), "balance" | "credits");
    let currency = unit.len() == 3 && unit.bytes().all(|b| b.is_ascii_uppercase());
    unit == "credits"
        || balance && (unit.is_empty() || currency || matches!(unit, "points" | "DIEM"))
        || matches!(unit, "points" | "DIEM" | "USD" | "CNY" | "EUR")
            && w.id.eq_ignore_ascii_case(unit)
}

fn percent(n: f64) -> String {
    if n > 0. && n < 1. {
        format!("{n:.1}%")
    } else {
        format!("{n:.0}%")
    }
}

/// Keep the value and its grammatical unit separate for the small widget.
/// The spoken version preserves all digits, including very large counters.
#[derive(Default)]
struct Quantity {
    value: String,
    unit: String,
    detail: String,
    spoken: String,
}

impl Options {
    fn quantity(&self, n: i64, unit: &str) -> Quantity {
        let number = count(n, false);
        let (ko, suffix) = match unit {
            "requests" => ("요청", "회"),
            "credits" => ("크레딧", ""),
            "tokens" => ("토큰", ""),
            "models" => ("모델", "개"),
            "resets" => ("초기화", "회"),
            "flows" => ("플로", "개"),
            "predictions" => ("예측", "회"),
            _ => ("", ""),
        };
        let unit = if ko.is_empty() {
            short(unit)
        } else if self.ko {
            ko.into()
        } else if n == 1 {
            unit.trim_end_matches('s').into()
        } else {
            unit.into()
        };
        let spoken = if self.ko && !suffix.is_empty() {
            format!("{unit} {number}{suffix}")
        } else if unit.is_empty() {
            number.clone()
        } else {
            format!("{number} {unit}")
        };
        let value = if number.len() > 12 {
            compact(n)
        } else {
            number
        };
        Quantity {
            value,
            unit,
            spoken,
            detail: String::new(),
        }
    }
}

impl Context<'_> {
    fn entry(&self, row: &Provider) -> Entry {
        if !row.enabled {
            return self.empty(State::Disabled, false);
        }
        let local = row
            .local_usage
            .as_ref()
            .filter(|local| local.state.readable());
        let history = row
            .history
            .as_ref()
            .filter(|h| h.state.readable() && !h.days.is_empty());
        let local_metric =
            self.request.kind == Kind::Metric && self.request.metric == Metric::TodayTokens;
        if !local_metric
            && row.limits.state == State::AccessDenied
            && local.is_none()
            && history.is_none()
        {
            return self.empty(State::AccessDenied, false);
        }
        let limits =
            (row.limits.state.readable() && !row.limits.windows.is_empty()).then_some(&row.limits);
        match self.request.kind {
            Kind::Metric => self.metric(row, local, history, limits),
            Kind::History => history.map(|h| self.history(h)).unwrap_or_else(|| {
                self.empty(
                    row.history.as_ref().map_or(row.limits.state, |h| h.state),
                    true,
                )
            }),
            Kind::Limits if limits.is_some() => self.limits(row, local, history),
            Kind::Limits | Kind::Overview => {
                if let Some(mut entry) = self.tokens(local) {
                    if self.request.family == Family::Large
                        && let Some(history) = history
                    {
                        // A fresh token total must not make stale history look current.
                        if history.state != State::Stale || entry.state == State::Stale {
                            self.chart(&mut entry, history);
                        }
                    }
                    entry
                } else if limits.is_some() {
                    self.limits(row, local, history)
                } else {
                    self.empty(row.limits.state, false)
                }
            }
        }
    }

    fn empty(&self, state: State, history: bool) -> Entry {
        let r = self.request;
        let label = if history {
            r.text("로컬 기록 없음", "No local history")
        } else {
            match state {
                State::Disabled => r.text("제공업체 꺼짐", "Provider is off"),
                State::Loading => r.text("확인 중…", "Checking usage…"),
                State::NeedsAuth => r.text("로그인 필요", "Sign in to continue"),
                State::AccessDenied => {
                    r.text("사용량 파일을 읽을 수 없음", "Usage file unavailable")
                }
                State::Unsupported => r.text("설정 확인 필요", "Check provider setup"),
                State::Error => r.text("가져오기 실패", "Refresh failed"),
                _ => r.text("데이터 대기 중", "Waiting for usage"),
            }
        };
        let note = if history {
            r.text(
                "Codex와 Claude의 로컬 기록을 지원합니다.",
                "History uses local Codex and Claude sessions.",
            )
        } else {
            r.text(
                "CodeRim Preview에서 사용량을 새로고침하세요.",
                "Open CodeRim Preview to refresh usage.",
            )
        };
        Entry {
            mode: "empty",
            state,
            label: label.into(),
            note: note.into(),
            ..Entry::default()
        }
    }

    fn tokens(&self, local: Option<&LocalUsage>) -> Option<Entry> {
        let local = local?;
        let value = local.totals.get(&Period::Today)?.total();
        let r = self.request;
        let label = if local.state == State::Stale {
            r.text("마지막 토큰 수", "Last known tokens")
        } else {
            r.text("오늘 토큰", "Today’s tokens")
        };
        Some(Entry {
            mode: "tokens",
            state: local.state,
            updated_at: local.updated_at.map(|t| t.as_second()),
            label: label.into(),
            note: r.text("이 Mac", "This Mac").into(),
            value: compact(value),
            spoken_value: count(value, false),
            ..Entry::default()
        })
    }

    fn empty_tokens(&self, row: &Provider) -> Entry {
        let r = self.request;
        let (state, label, note) = match row.local_usage.as_ref().map(|u| u.state) {
            Some(State::Loading) => return self.empty(State::Loading, false),
            Some(state @ (State::AccessDenied | State::Error)) => (
                state,
                r.text("기록을 읽을 수 없음", "Cannot read usage"),
                r.text(
                    "세션 파일 접근 권한을 확인하세요.",
                    "Check access to the session files.",
                ),
            ),
            Some(State::Disabled) => (
                State::Disabled,
                r.text("기기 기록 수집 꺼짐", "Collection is off"),
                r.text(
                    "제공업체 설정에서 수집을 켜세요.",
                    "Turn on collection in Providers.",
                ),
            ),
            _ if matches!(row.id.as_str(), "codex" | "claude") => (
                State::Unavailable,
                r.text("로컬 사용량 없음", "No local usage"),
                r.text(
                    "세션을 시작한 뒤 CodeRim에서 새로고침하세요.",
                    "Start a session, then refresh in CodeRim.",
                ),
            ),
            _ => (
                State::Unsupported,
                r.text("기기 기록 미지원", "No local tracking"),
                r.text(
                    "Codex 또는 Claude Code를 선택하세요.",
                    "Choose Codex or Claude Code.",
                ),
            ),
        };
        Entry {
            mode: "empty",
            state,
            label: label.into(),
            note: note.into(),
            ..Entry::default()
        }
    }

    fn metric(
        &self,
        row: &Provider,
        local: Option<&LocalUsage>,
        history: Option<&History>,
        limits: Option<&Limits>,
    ) -> Entry {
        let r = self.request;
        let credits = limits.and_then(|l| l.windows.iter().find(credit));
        let metric = match r.metric {
            Metric::Automatic if credits.is_some() => Metric::Credits,
            Metric::Automatic if local.is_some() => Metric::TodayTokens,
            other => other,
        };
        match metric {
            Metric::TodayTokens => self.tokens(local).unwrap_or_else(|| self.empty_tokens(row)),
            Metric::TodayCost | Metric::MonthCost => {
                self.cost(metric == Metric::TodayCost, history)
            }
            Metric::Credits | Metric::Automatic => {
                let window = if metric == Metric::Credits {
                    credits
                } else {
                    limits.and_then(|_| row.headline(Profile::Mac))
                };
                let Some(window) = window else {
                    if metric == Metric::Automatic {
                        return self.empty(row.limits.state, false);
                    }
                    return Entry {
                        mode: "metric",
                        state: State::Unavailable,
                        value: "—".into(),
                        label: r.text("크레딧 정보 없음", "Credits not reported").into(),
                        ..Entry::default()
                    };
                };
                let reading = self.window(row, window);
                let mut value = reading.value;
                let mut label = reading.name;
                if let Some((amount, currency)) = value.rsplit_once(' ')
                    && currency.len() == 3
                    && currency.bytes().all(|b| b.is_ascii_uppercase())
                {
                    label.push_str(" · ");
                    label.push_str(currency);
                    value = amount.into();
                }
                Entry {
                    mode: "metric",
                    state: row.limits.state,
                    updated_at: row.limits.updated_at.map(|t| t.as_second()),
                    value,
                    label,
                    note: reading.detail,
                    spoken_value: reading.spoken_value,
                    ..Entry::default()
                }
            }
        }
    }

    fn latest_label(&self, history: &History) -> &'static str {
        let latest = history
            .days
            .last()
            .map(|day| self.zone.to_datetime(day.date).date());
        if history.state == State::Stale || latest != Some(self.zone.to_datetime(self.now).date()) {
            self.request.text("최근", "Latest")
        } else {
            self.request.text("오늘", "Today")
        }
    }

    fn cost(&self, daily: bool, history: Option<&History>) -> Entry {
        let r = self.request;
        let (amount, partial) = if daily {
            history
                .and_then(|h| h.days.last())
                .map(|day| (day.estimated_cost_usd, day.cost_is_partial))
        } else {
            history.map(|h| (h.estimated_cost_usd, h.cost_is_partial))
        }
        .unwrap_or((None, false));
        let period = if daily {
            history
                .map(|h| self.latest_label(h))
                .unwrap_or_else(|| r.text("오늘", "Today"))
        } else {
            r.text("30일", "30 days")
        };
        let note = if amount.is_none() {
            r.text("예상 비용 없음", "No estimate available")
        } else if partial {
            r.text("단가 없는 사용량 제외", "Unpriced usage excluded")
        } else {
            r.text("이 Mac", "This Mac")
        };
        Entry {
            mode: "metric",
            state: history.map(|h| h.state).unwrap_or(State::Unavailable),
            updated_at: history.map(|h| h.updated_at.as_second()),
            value: amount.map_or_else(|| "—".into(), |n| dollars(n, partial)),
            label: format!(
                "{} · {}",
                period,
                r.text("예상 API 비용", "estimated API cost")
            ),
            note: note.into(),
            ..Entry::default()
        }
    }

    fn day(&self, at: Timestamp) -> String {
        let date = self.zone.to_datetime(at).date();
        if self.request.ko {
            format!("{}월 {}일", date.month(), date.day())
        } else {
            format!("{} {}", date.strftime("%b"), date.day())
        }
    }

    fn chart(&self, entry: &mut Entry, h: &History) {
        entry.bars = bars(h);
        entry.history_stale = h.state == State::Stale;
        let days = entry.bars.len();
        let tokens = count(h.total_tokens, false);
        entry.chart_label = if self.request.ko {
            format!("{days}일간 일별 사용량. 합계 {tokens} 토큰")
        } else {
            format!("Daily usage over {days} days. {tokens} tokens in total")
        };
        if let Some(first) = h.days.get(h.days.len() - days)
            && let Some(last) = h.days.last()
        {
            entry.chart_dates = vec![self.day(first.date), self.day(last.date)];
        }
    }

    fn history(&self, h: &History) -> Entry {
        let r = self.request;
        let mut totals = Vec::new();
        let mut total = |label: &str, day, tokens, cost: Option<f64>, partial| {
            totals.push(Total {
                label: label.into(),
                day,
                value: compact(tokens),
                spoken_value: count(tokens, false),
                cost: cost.map(|v| dollars(v, partial)),
            });
        };
        if let Some(day) = h.days.last() {
            total(
                self.latest_label(h),
                None,
                day.tokens,
                day.estimated_cost_usd,
                day.cost_is_partial,
            );
        }
        total(
            r.text("30일", "30 days"),
            None,
            h.total_tokens,
            h.estimated_cost_usd,
            h.cost_is_partial,
        );
        if r.family == Family::Large
            && let Some(peak) = h.days.iter().max_by_key(|day| day.tokens)
        {
            total(
                r.text("최대", "Peak day"),
                Some(self.day(peak.date)),
                peak.tokens,
                peak.estimated_cost_usd,
                peak.cost_is_partial,
            );
        }
        let note = if h.state == State::Stale {
            r.text("마지막 기록 · 이 Mac", "Last known history · This Mac")
        } else if h.estimated_cost_usd.is_none() {
            r.text("이 Mac · 30일", "This Mac · 30 days")
        } else if h.cost_is_partial {
            r.text(
                "예상 API 비용 · 단가 없는 사용량 제외",
                "Estimated API cost · Unpriced usage excluded",
            )
        } else {
            r.text("이 Mac · 예상 API 비용", "This Mac · Estimated API cost")
        };
        let mut entry = Entry {
            mode: "history",
            state: h.state,
            updated_at: Some(h.updated_at.as_second()),
            label: r.text("일별 토큰", "Daily tokens").into(),
            note: note.into(),
            totals,
            ..Entry::default()
        };
        self.chart(&mut entry, h);
        entry
    }

    fn window(&self, row: &Provider, window: &Window) -> Reading {
        let r = self.request;
        let percentage = window.remaining_percent();
        let mut amount = if let Some(n) = window.remaining_count.or(window.used_count) {
            self.counts(window, n)
        } else if let Some(display) = &window.display_value {
            self.display(window, display)
        } else if let Some(n) = percentage {
            let label = r.text("남음", "remaining");
            let value = percent(n);
            let spoken = format!("{value} {label}");
            Quantity {
                value,
                unit: label.into(),
                detail: label.into(),
                spoken,
            }
        } else {
            Quantity {
                value: "—".into(),
                spoken: "—".into(),
                ..Quantity::default()
            }
        };
        if row.fidelity != "official" && amount.value != "—" {
            amount.value.insert(0, '~');
            amount.spoken.insert_str(0, r.text("약 ", "About "));
        }
        let warning = match percentage {
            _ if row.limits.state == State::Stale => "",
            Some(n) if n <= 10. => r.text("매우 낮음", "Critical"),
            Some(n) if n <= 25. => r.text("낮음", "Low"),
            _ => "",
        };
        let reset = window
            .resets_at
            .filter(|at| row.limits.state != State::Stale && *at > self.now)
            .map(|t| t.as_second());
        let name = match window.name.as_str() {
            "Session" => r.text("세션", "Session"),
            "Weekly" => r.text("주간", "Weekly"),
            "Daily" => r.text("일간", "Daily"),
            "Monthly" => r.text("월간", "Monthly"),
            "Balance" => r.text("잔액", "Balance"),
            "Credits" => r.text("크레딧", "Credits"),
            other => other,
        };
        Reading {
            name: short(name),
            value: amount.value,
            unit: amount.unit,
            detail: amount.detail,
            spoken_value: amount.spoken,
            remaining: percentage,
            warning,
            reset,
            reset_label: reset.map(|at| r.duration((at - self.now.as_second() + 59) / 60)),
            reset_title: r.text("초기화", "Reset"),
        }
    }

    fn display(&self, w: &Window, display: &str) -> Quantity {
        let r = self.request;
        let display = short(display);
        // Keep the ISO code beside its amount and all reported decimals.
        // For a split balance the paid/granted breakdown is secondary.
        let (head, extra) = display.split_once(" · ").unwrap_or((&display, ""));
        let left = r.text("남음", "left");
        let (primary, direction) = if let Some(value) = head.strip_suffix(" remaining") {
            (value, left)
        } else if let Some(value) = head.strip_suffix(" used") {
            (value, r.text("사용", "used"))
        } else {
            (head, "")
        };
        let (value, unit) = if w.unit.as_deref() == Some("credits")
            && let Some(number) = primary.strip_suffix(" credits")
        {
            (number.to_string(), r.text("크레딧", "credits").to_string())
        } else {
            (primary.to_string(), String::new())
        };
        let mut detail = format!("{unit} {direction}").trim().to_owned();
        if !extra.is_empty() {
            if !detail.is_empty() {
                detail.push_str(" · ");
            }
            if r.ko {
                detail.push_str(&extra.replace("Paid ", "유료 ").replace("Granted ", "지급 "));
            } else {
                detail.push_str(extra);
            }
        }
        if let Some(n) = w.remaining_percent()
            && !head.contains('%')
        {
            if direction == left {
                detail.push_str(&format!(" ({})", percent(n)));
            } else {
                if !detail.is_empty() {
                    detail.push_str(" · ");
                }
                detail.push_str(&format!("{} {left}", percent(n)));
            }
        }
        let spoken = format!("{value} {detail}").trim_end().to_owned();
        Quantity {
            value,
            unit,
            detail,
            spoken,
        }
    }

    fn counts(&self, w: &Window, primary: i64) -> Quantity {
        let r = self.request;
        let unit = w.unit.as_deref().unwrap_or("");
        let quantity = r.quantity(primary, unit);
        let left = r.text("남음", "left");
        let used = r.text("사용", "used");
        let remaining = w.remaining_count.is_some();
        let direction = if remaining { left } else { used };
        let mut detail = format!("{} {direction}", quantity.unit)
            .trim_start()
            .to_owned();
        let mut spoken = format!("{} {direction}", quantity.spoken);
        if let Some(n) = w.remaining_percent() {
            let suffix = if remaining {
                format!(" ({})", percent(n))
            } else {
                format!(" · {} {left}", percent(n))
            };
            detail.push_str(&suffix);
            spoken.push_str(&suffix);
        }
        if remaining && let Some(n) = w.used_count {
            let consumed = r.quantity(n, unit);
            let secondary = if w.display_value.is_none() && consumed.spoken.chars().count() <= 18 {
                &consumed.spoken
            } else {
                &consumed.value
            };
            detail.push_str(&format!("\n{secondary} {used}"));
            spoken.push_str(&format!(" · {} {used}", consumed.spoken));
        }
        if let Some(display) = &w.display_value {
            if display.split(" · ").any(|s| s == "Unlimited") {
                let unlimited = r.text(" · 무제한", " · Unlimited");
                spoken.push_str(unlimited);
                detail.push_str(unlimited);
            } else if let Some((_, cap)) = display.split_once(" / ")
                && let Some((number, suffix)) = cap.trim_end_matches(" remaining").split_once(' ')
                && suffix == unit
                && let Ok(n) = number.parse::<i64>()
                && n >= 0
            {
                let limit = r.text("한도", "Limit");
                let cap = r.quantity(n, unit);
                detail.push_str(&format!(" · {limit} {}", cap.value));
                spoken.push_str(&format!(" · {limit} {}", cap.spoken));
            }
        }
        Quantity {
            detail,
            spoken,
            ..quantity
        }
    }

    fn limits(
        &self,
        row: &Provider,
        local: Option<&LocalUsage>,
        history: Option<&History>,
    ) -> Entry {
        let max = if self.request.family == Family::Large {
            4
        } else {
            2
        };
        let limits = &row.limits;
        let preferred = row
            .headline(Profile::Mac)
            .filter(|_| limits.windows.len() > max);
        let windows = preferred
            .into_iter()
            .chain(
                limits
                    .windows
                    .iter()
                    .filter(|w| preferred.is_none_or(|p| p.id != w.id)),
            )
            .take(max)
            .map(|w| self.window(row, w))
            .collect();
        let extra_windows = limits.windows.len().saturating_sub(max);
        let extra_label = if extra_windows == 0 {
            String::new()
        } else if self.request.ko {
            format!("CodeRim에서 한도 {extra_windows}개 더 보기")
        } else if extra_windows == 1 {
            "1 more limit in CodeRim".into()
        } else {
            format!("{extra_windows} more limits in CodeRim")
        };
        let mut entry = Entry {
            mode: "limits",
            state: limits.state,
            updated_at: limits.updated_at.map(|t| t.as_second()),
            windows,
            extra_windows,
            extra_label,
            ..Entry::default()
        };
        // Local collection and online quota checks have independent ages.
        // Keep the history's own stale marker alongside the limits.
        if self.request.family == Family::Large
            && let Some(h) = history
        {
            let mut chart = self.history(h);
            chart.totals.truncate(2);
            entry.bars = chart.bars;
            entry.chart_label = chart.chart_label;
            entry.chart_dates = chart.chart_dates;
            entry.history_stale = chart.history_stale;
            entry.totals = chart.totals;
            entry.note = chart.note;
        } else if self.request.family != Family::Small
            && let Some(tokens) = self.tokens(local)
        {
            let label = if tokens.state == State::Stale {
                self.request
                    .text("마지막 값 · 이 Mac", "Last known · This Mac")
            } else {
                self.request.text("오늘 · 이 Mac", "Today · This Mac")
            };
            let unit = self.request.text("토큰", "tokens");
            entry.totals.push(Total {
                label: label.into(),
                day: None,
                value: format!("{} {unit}", tokens.value),
                spoken_value: format!("{} {unit}", tokens.spoken_value),
                cost: None,
            });
        }
        entry
    }
}

fn bars(history: &History) -> Vec<f64> {
    let shown = &history.days[history.days.len().saturating_sub(30)..];
    let peak = shown.iter().map(|d| d.tokens).max().unwrap_or(1).max(1) as f64;
    shown.iter().map(|d| d.tokens as f64 / peak).collect()
}

#[cfg(test)]
mod tests;
