//! Presentation shared by the dashboard, lock screen and Dynamic Island.
//! SwiftUI lays out this value. No quota, freshness or navigation decisions
//! are delegated to the extension.
use coderim_contracts::State;
use coderim_mobile::{Activity, Command, Navigation, Phase, SnapshotResponse};
use coderim_presentation::count;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) struct Locale(pub bool);
impl Locale {
    pub(crate) fn t(self, en: &'static str, ko: &'static str) -> &'static str {
        if self.0 { ko } else { en }
    }
    fn phase(self, phase: Phase) -> &'static str {
        match phase {
            Phase::Waiting => self.t("Needs input", "입력 대기"),
            Phase::Working => self.t("Working", "작업 중"),
            Phase::Idle => self.t("Idle", "대기 중"),
            Phase::Unavailable => self.t("Unavailable", "확인 불가"),
        }
    }
}

pub(crate) fn text(value: &str, limit: usize) -> String {
    value.trim().chars().filter(|c|!c.is_control() && !matches!(*c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')).take(limit).collect()
}
fn symbol(platform: &str) -> &'static str {
    if platform == "windows" {
        "pc"
    } else {
        "laptopcomputer"
    }
}

pub(crate) fn choices(response: &SnapshotResponse) -> Value {
    let focus = response.state.focus.as_ref();
    let provider = response.state.providers.first();
    let devices:Vec<_>=response.devices.iter().flatten().map(|d|json!({
        "id":d.id,"name":text(&d.name,32),"symbol":symbol(&d.platform),"online":d.online,
        "selected":focus.is_some_and(|current|current.device_id==d.id),"lastSeen":d.last_seen,
    })).collect();
    let services:Vec<_>=response.display_providers.iter().flatten().map(|p|
        json!({"id":p.id,"name":text(&p.name,32),"selected":provider.is_some_and(|s|s.id==p.id)})).collect();
    let filters:Vec<_>=response.filter_options().into_iter().map(|p|
        json!({"id":p.id,"name":text(&p.name,32),"selected":response.preferences.includes(&p.id)})).collect();
    json!({"devices":devices,"services":services,"filters":filters,"all":response.preferences.provider_ids.is_empty()})
}

fn button(nav: Navigation, title: &str, spoken: &str, icon: Option<&str>) -> Value {
    if nav.validate().is_err() {
        return Value::Null;
    }
    let command = serde_json::to_string(&Command::Navigate { navigation: nav }).unwrap_or_default();
    json!({"name":title,"spoken":spoken,"icon":icon,"command":command})
}

fn controls(s: &Activity, l: Locale) -> Value {
    let Some(focus) = &s.focus else {
        return Value::Null;
    };
    let nav = |axis: &str, direction| Navigation {
        axis: axis.into(),
        direction,
        expected_revision: s.view_revision.unwrap_or(0),
        picker_version: Some(2),
        ..Default::default()
    };
    let picker = s.provider_picker.as_ref().filter(|p| p.is_open);
    let picker_button = (focus.provider_count > 1).then(|| {
        let (name, icon) = if picker.is_some() {
            (l.t("Close picker", "선택 닫기"), "xmark")
        } else {
            (l.t("Choose provider", "서비스 선택"), "chevron.down")
        };
        button(nav("provider-picker", 1), name, name, Some(icon))
    });
    let device_button = (focus.device_count > 1).then(|| {
        let name = l.t("Next device", "다음 컴퓨터");
        button(nav("device", 1), name, name, Some("arrow.right"))
    });
    let mut choices = Vec::new();
    let mut actions = Vec::new();
    let mut caption = String::new();
    if let Some(picker) = picker {
        for option in &picker.options {
            let name = text(&option.name, 32);
            let label = if l.0 {
                format!("{name} 보기")
            } else {
                format!("Show {name}")
            };
            let mut request = nav("provider", 1);
            request.provider_id = Some(option.id.clone());
            request.device_id = Some(focus.device_id.clone());
            let mut value = button(request, &name, &label, None);
            if value.is_null() {
                continue;
            }
            value["selected"] = json!(s.providers.first().is_some_and(|p| p.id == option.id));
            value["pinned"] = json!(option.is_pinned);
            value["phase"] = json!(option.phase);
            value["provider"] = json!(option.id);
            choices.push(value);
        }
        for group in picker.groups.iter().flatten() {
            let name = format!(
                "{}–{}",
                text(&group.first_name, 18),
                text(&group.last_name, 18)
            );
            let mut request = nav("provider-group", 1);
            request.group_id = Some(group.id.clone());
            let entry = button(
                request,
                &name,
                &format!("{name} · {}", group.count),
                Some("folder"),
            );
            if !entry.is_null() {
                choices.push(entry);
            }
        }
        let mut add = |axis: &str, direction, name: &str, icon: &str| {
            actions.push(button(nav(axis, direction), name, name, Some(icon)))
        };
        match picker.mode.as_deref() {
            Some("quick" | "all") => {
                if picker.can_go_back == Some(true) {
                    add("provider-back", 1, l.t("Back", "뒤로"), "chevron.left");
                }
                if picker.mode.as_deref() == Some("quick") && focus.provider_count > 3 {
                    add(
                        "provider-all",
                        1,
                        l.t("All providers", "전체 서비스"),
                        "square.grid.2x2",
                    );
                }
                if picker.is_current_pinned == Some(true) {
                    add("provider-pin", 1, l.t("Unpin", "고정 해제"), "pin.slash");
                } else if picker.can_pin_current == Some(true) {
                    add("provider-pin", 1, l.t("Pin", "고정"), "pin");
                }
                caption = if picker.mode.as_deref() == Some("all") {
                    l.t("All providers", "전체 서비스")
                } else if picker.can_pin_current == Some(false)
                    && picker.is_current_pinned != Some(true)
                {
                    l.t("Three pins in use", "고정 3개 사용 중")
                } else {
                    l.t("Quick access", "빠른 선택")
                }
                .into();
            }
            _ => {
                if picker.page_count > 1 {
                    add(
                        "provider-page",
                        -1,
                        l.t("Previous page", "이전 페이지"),
                        "chevron.left",
                    );
                    add(
                        "provider-page",
                        1,
                        l.t("Next page", "다음 페이지"),
                        "chevron.right",
                    );
                }
                caption = format!("{} / {}", picker.page.saturating_add(1), picker.page_count);
            }
        }
    }
    json!({"picker":picker_button,"device":device_button,"open":picker.is_some(),
        "choices":choices,"actions":actions,"caption":caption})
}

pub(crate) fn card(s: &Activity, now: f64, forced_stale: bool, l: Locale) -> Value {
    let stale = forced_stale || s.stale(now);
    let p = s.providers.first();
    let focus = s.focus.as_ref();
    let healthy = |state| matches!(state, State::Ready | State::Partial);
    let current = !stale
        && p.is_some_and(|p| {
            healthy(p.state)
                && p.updated_at.is_some_and(|at| now - at <= 300.)
                && !p
                    .windows
                    .iter()
                    .any(|w| w.resets_at.is_some_and(|at| at <= now))
        });
    let windows: Vec<_> = p
        .into_iter()
        .flat_map(|p| &p.windows)
        .map(|w| {
            let amount = w.remaining_percent.filter(|_| current);
            let raw = text(&w.name, 32);
            let name = if l.0 {
                match raw.to_ascii_lowercase().as_str() {
                    "5 hours" | "5h" | "five hour" => "5시간".into(),
                    "weekly" | "week" => "주간".into(),
                    "daily" | "day" => "일간".into(),
                    "monthly" | "month" => "월간".into(),
                    _ => raw,
                }
            } else {
                raw
            };
            json!({"name":name,"value":amount.map_or_else(||"—".to_string(),|n|format!("{n:.0}%")),
            "fraction":amount.map(|n|n/100.),"resetsAt":w.resets_at.filter(|at|*at>now)})
        })
        .collect();
    let tokens = p
        .filter(|p| !stale && healthy(p.local_state))
        .and_then(|p| p.today_tokens);
    let today = tokens.map_or_else(|| "—".into(), |n| count(n, n >= 10_000));
    let today_spoken = tokens.map_or_else(
        || l.t("No local reading", "로컬 사용량 없음").into(),
        |n| {
            if l.0 {
                format!("이 컴퓨터의 오늘 사용량 {} 토큰", count(n, false))
            } else {
                format!("Today on this device: {} tokens", count(n, false))
            }
        },
    );
    let phase = if stale {
        l.t("Offline", "오프라인")
    } else if s.waiting_count > 0 {
        l.phase(Phase::Waiting)
    } else if s.working_count > 0 {
        l.phase(Phase::Working)
    } else if s.unavailable_count > 0 {
        l.phase(Phase::Unavailable)
    } else if p.is_some_and(|p| p.state == State::NeedsAuth) {
        l.t("Sign in on desktop", "컴퓨터에서 로그인")
    } else if !current && p.is_some() {
        l.t("Waiting for usage", "사용량 대기 중")
    } else {
        l.phase(Phase::Idle)
    };
    let tone = if stale {
        "offline"
    } else if s.waiting_count > 0 {
        "waiting"
    } else if s.working_count > 0 {
        "working"
    } else {
        "neutral"
    };
    let sessions:Vec<_>=s.sessions.iter().filter(|_|!stale).take(2).enumerate().map(|(i,t)|
        json!({"id":i,"phase":l.phase(t.phase),"title":text(&t.title,60),"since":t.since})).collect();
    let position = focus.filter(|f| f.provider_count > 0).map(|f| {
        if l.0 {
            format!("{} / {}", f.provider_index, f.provider_count)
        } else {
            format!("{} of {}", f.provider_index, f.provider_count)
        }
    });
    let remaining = windows
        .first()
        .and_then(|w| w["value"].as_str())
        .unwrap_or("—");
    let fraction = windows.first().map(|w| &w["fraction"]);
    // A stale quota does not disconnect an otherwise live computer.
    // ActivityKit's stale date matches the relay heartbeat deadline.
    let stale_at = s.stale_at;
    json!({
        "provider":p.map(|p|text(&p.name,32)).unwrap_or_else(||l.t("No service","서비스 없음").into()),
        "providerID":p.map(|p|p.id.as_str()).unwrap_or_default(),
        "device":focus.map(|f|text(&f.device_name,32)).unwrap_or_else(||l.t("No computer","컴퓨터 없음").into()),
        "symbol":symbol(focus.map(|f|f.platform.as_str()).unwrap_or_default()),
        "position":position,"remaining":remaining,"fraction":fraction,"windows":windows,
        "today":today,"todaySpoken":today_spoken,"phase":phase,"tone":tone,"offline":stale,
        "sessions":sessions,"extra":if stale{0}else{s.additional_session_count},
        "controls":controls(s,l),"staleAt":stale_at,"updatedAt":s.updated_at,
        "notice":s.notice.as_ref().map(|n|text(n,160)),
    })
}
