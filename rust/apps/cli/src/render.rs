//! Text-only projections. Strip user-provided control characters before
//! applying terminal escape sequences, even when color is explicitly enabled.

use crate::options::Options;
use coderim_contracts::{
    LocalUsage, Period, Profile, Provider, Snapshot, State, Timestamp, View, Window,
};
use jiff::tz::TimeZone;
use std::{
    env,
    io::{self, IsTerminal},
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn safe(text: &str) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        .collect()
}

fn number(n: i64) -> String {
    let digits = n.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.char_indices() {
        if index != 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(ch);
    }
    output
}

fn quantity(n: i64, unit: Option<&str>) -> String {
    let Some(unit) = unit.filter(|u| !u.is_empty()) else {
        return number(n);
    };
    let label = match (n, unit) {
        (1, "requests" | "credits" | "tokens" | "models" | "resets" | "flows" | "predictions") => {
            unit.trim_end_matches('s')
        }
        _ => unit,
    };
    format!("{} {label}", number(n))
}

/// Separate absolute balances from the percentage. A cap only exists if
/// the provider reported it; a rounded percentage cannot recover one.
fn quantities(item: &Window) -> Vec<String> {
    let unit = item.unit.as_deref();
    let mut parts = Vec::new();
    for (count, direction) in [(item.remaining_count, "left"), (item.used_count, "used")] {
        if let Some(n) = count {
            parts.push(format!("{} {direction}", quantity(n, unit)));
        }
    }
    let Some(value) = item
        .display_value
        .as_deref()
        .filter(|v| !v.trim().is_empty())
    else {
        return parts;
    };
    if parts.is_empty() {
        parts.push(value.into());
    } else if let Some((_, cap)) = value.split_once(" / ")
        && let Some((number, suffix)) = cap.trim_end_matches(" remaining").split_once(' ')
        && Some(suffix) == unit
        && let Ok(n) = number.parse::<i64>()
        && n >= 0
    {
        parts.push(format!("Limit {}", quantity(n, unit)));
    } else if value.split(" · ").any(|part| part == "Unlimited") {
        parts.push("Unlimited".into());
    } else if !parts.iter().any(|s| s == value)
        && ![item.remaining_count, item.used_count]
            .into_iter()
            .flatten()
            .any(|n| {
                value == n.to_string()
                    || unit.is_some_and(|u| {
                        value == format!("{n} {u} left") || value == format!("{n} {u} used")
                    })
            })
    {
        // Retain currencies, precise decimals and other adapter captions.
        parts.push(value.into());
    }
    parts
}

fn duration(later: Timestamp, earlier: Timestamp) -> String {
    let seconds = (later.as_nanosecond() - earlier.as_nanosecond()).max(0) / 1_000_000_000;
    match seconds {
        86_400.. => format!("{}d {}h", seconds / 86_400, (seconds % 86_400) / 3600),
        3600.. => format!("{}h {}m", seconds / 3600, (seconds % 3600) / 60),
        60.. => format!("{}m", seconds / 60),
        _ => format!("{seconds}s"),
    }
}

fn local_state(usage: &LocalUsage, period: Period) -> State {
    if usage.state.readable() && !usage.totals.contains_key(&period) {
        return State::Unavailable;
    }
    if period == Period::AllTime
        && usage.history_complete == Some(false)
        && usage.state == State::Ready
    {
        State::Partial
    } else {
        usage.state
    }
}

fn fit(value: &str, width: usize, pad: bool) -> String {
    let clean = safe(value);
    let clipped = clean.width() > width;
    let budget = width.saturating_sub(usize::from(clipped));
    let mut output = String::new();
    let mut used = 0;
    for g in clean.graphemes(true) {
        if used + g.width() > budget {
            break;
        }
        output.push_str(g);
        used += g.width();
    }
    if clipped && width > 0 {
        output.push('…');
        used += 1;
    }
    if pad {
        output.push_str(&" ".repeat(width.saturating_sub(used)));
    }
    output
}

struct Terminal {
    width: usize,
    color: bool,
}

impl Terminal {
    fn new(options: &Options) -> Self {
        let tty = io::stdout().is_terminal();
        let color = options.color.unwrap_or_else(|| {
            tty && env::var_os("NO_COLOR").is_none()
                && env::var_os("TERM").is_none_or(|term| term != "dumb")
        });
        let measured = terminal_size::terminal_size_of(io::stdout())
            .map(|(width, _)| usize::from(width.0))
            .filter(|w| *w >= 40 && tty);
        let width = options
            .width
            .unwrap_or_else(|| measured.unwrap_or(96).min(96));
        Self { width, color }
    }

    fn paint(&self, value: &str, tone: u8) -> String {
        if self.color {
            format!("\x1b[{tone}m{value}\x1b[0m")
        } else {
            value.to_owned()
        }
    }

    fn wrap(&self, lines: &mut Vec<String>, label: &str, value: &str) {
        let label_width = if self.width < 76 { 12 } else { 22 };
        let budget = self.width - label_width - 2;
        let mut line = format!("{}  ", fit(label, label_width, true));
        let mut used = 0;
        for g in safe(value).graphemes(true) {
            let width = g.width();
            if used + width > budget {
                lines.push(line);
                line = " ".repeat(label_width + 2);
                used = 0;
            }
            line.push_str(g);
            used += width;
        }
        lines.push(line);
    }

    fn bar(&self, percent: f64, count: usize) -> String {
        let fill = (percent / 100.0 * count as f64).round() as usize;
        let tone = if percent <= 10.0 {
            31
        } else if percent <= 25.0 {
            33
        } else {
            36
        };
        self.paint(&"█".repeat(fill), tone) + &self.paint(&"░".repeat(count - fill), 2)
    }

    fn quota(&self, lines: &mut Vec<String>, row: &Provider, item: &Window, now: Timestamp) {
        let approximate = if row.fidelity == "official" { "" } else { "~" };
        let mut values = quantities(item).into_iter();
        let reset = item.resets_at.map(|at| {
            if at > now {
                format!("resets in {}", duration(at, now))
            } else {
                "reset pending".to_owned()
            }
        });
        let mut reset = reset.as_deref();
        if let Some(left) = item.remaining_percent() {
            let reading = format!("{approximate}{left:.1}% left");
            if self.width >= 76 {
                let label = (self.width / 4).min(24);
                let deadline = fit(reset.take().unwrap_or(""), self.width - label - 37, false);
                lines.push(format!(
                    "{}  {}  {}  {}",
                    fit(&item.name, label, true),
                    fit(&reading, 13, true),
                    self.bar(left, 16),
                    self.paint(&deadline, 2)
                ));
            } else {
                lines.push(format!("{} {reading}", fit(&item.name, 17, true)));
                lines.push(self.bar(left, 20));
            }
        } else {
            let first = values.next().unwrap_or_else(|| "unavailable".to_owned());
            self.wrap(lines, &item.name, &format!("{approximate}{first}"));
        }
        for value in values {
            self.wrap(lines, "", &format!("{approximate}{value}"));
        }
        if let Some(reset) = reset {
            lines.push(format!("  {}", self.paint(reset, 2)));
        }
    }

    fn local(&self, lines: &mut Vec<String>, row: &Provider, view: View, period: Period) {
        if let Some(usage) = row.local_usage.as_ref().filter(|u| u.state.readable())
            && let Some(tokens) = usage.totals.get(&period)
        {
            if !row.limits.windows.is_empty() {
                lines.push(String::new());
            }
            let state = local_state(usage, period);
            self.wrap(
                lines,
                &format!("{} · This Mac", period.label()),
                &format!("{} tokens [{}]", number(tokens.total()), state.as_str()),
            );
            self.wrap(
                lines,
                "Breakdown",
                &format!(
                    "Input {} · Cached input {} · Output {}",
                    number(tokens.input_tokens),
                    number(tokens.cached_input_tokens),
                    number(tokens.output_tokens)
                ),
            );
            if usage.state == State::Stale {
                self.wrap(lines, "Last known", &format!("{:.0}", usage.periods_as_of));
                // Mac v1 has a single freshness/quality state. A stale
                // reading can also have gaps in its underlying history.
                if usage.history_complete == Some(false) {
                    self.wrap(
                        lines,
                        "Local history",
                        "partial · some usage may be missing",
                    );
                }
            }
        } else if view == View::Tokens {
            let message = if matches!(row.id.as_str(), "codex" | "claude") {
                "unavailable — open CodeRim to collect usage."
            } else {
                "Not collected for this provider. Use limits to view its reported usage."
            };
            self.wrap(lines, "Local tokens", message);
        }
        if let Some(history) = row
            .history
            .as_ref()
            .filter(|h| h.state.readable() && !h.days.is_empty())
        {
            lines.push(String::new());
            self.wrap(
                lines,
                "30 days · This Mac",
                &format!(
                    "{} tokens [{}]",
                    number(history.total_tokens),
                    history.state.as_str()
                ),
            );
            let glyphs = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            let peak = history.days.iter().map(|day| day.tokens).max().unwrap_or(0);
            for segment in history.days.chunks(self.width) {
                let sparkline: String = segment
                    .iter()
                    .map(|day| {
                        if day.tokens == 0 {
                            '·'
                        } else {
                            glyphs[(i128::from(day.tokens) * 7 / i128::from(peak)) as usize]
                        }
                    })
                    .collect();
                lines.push(self.paint(&sparkline, 36));
            }
            if let Some(amount) = history.estimated_cost_usd {
                let (label, note) = if history.cost_is_partial {
                    ("Est. API subtotal", " · unpriced usage excluded")
                } else {
                    ("Est. API cost", "")
                };
                self.wrap(lines, label, &format!("${amount:.2} · 30 days{note}"));
            }
        }
    }

    fn mac(&self, row: &Provider, view: View, period: Period, now: Timestamp) -> String {
        // A Mac can collect logs without checking account limits. The snapshot
        // does not say whether an unavailable quota was intentionally skipped.
        let local = row.local_usage.as_ref();
        let local_status = local.map_or(State::Unavailable, |u| local_state(u, period));
        let local_primary = view == View::Tokens
            || view == View::Usage
                && matches!(row.limits.state, State::Unavailable | State::Disabled)
                && row.limits.windows.is_empty()
                && row.limits.message.is_none()
                && local_status.readable();
        let state = if local_primary {
            if row.enabled {
                local_status
            } else {
                State::Disabled
            }
        } else {
            row.limits.state
        }
        .as_str();
        let title = if let Some(plan) = &row.plan {
            format!("{} · {plan}", row.name)
        } else {
            row.name.clone()
        };
        let title = fit(&title, self.width - state.len() - 4, true);
        let mut lines = vec![
            format!(
                "{}  {}",
                self.paint(&title, 1),
                self.paint(
                    &state.to_ascii_uppercase(),
                    if state == "ready" { 36 } else { 33 }
                )
            ),
            self.paint(&"─".repeat(self.width), 2),
        ];
        if view != View::Tokens {
            for item in &row.limits.windows {
                self.quota(&mut lines, row, item, now);
            }
            if let Some(message) = &row.limits.message {
                self.wrap(&mut lines, "Status", message);
            } else if row.limits.windows.is_empty() && matches!(row.id.as_str(), "codex" | "claude")
            {
                self.wrap(&mut lines, "Limits", "No account limit reading.");
            } else if row.limits.windows.is_empty() {
                self.wrap(
                    &mut lines,
                    "Usage",
                    "No reading yet. Check provider settings.",
                );
            }
            if row.limits.state == State::Stale {
                self.wrap(
                    &mut lines,
                    "Freshness",
                    "Last known reading. Open CodeRim to refresh.",
                );
            }
        }
        if view != View::Limits {
            self.local(&mut lines, row, view, period);
        }
        let updated = if local_primary {
            local.and_then(|u| u.updated_at)
        } else {
            row.limits.updated_at
        };
        if let Some(at) = updated {
            lines.push(self.paint(&format!("Updated {} ago", duration(now, at)), 2));
        } else if view == View::Usage
            && let Some(at) = local.and_then(|u| u.updated_at)
        {
            lines.push(self.paint(
                &format!("Local source checked {} ago", duration(now, at)),
                2,
            ));
        }
        lines.join("\n")
    }
}

fn percent(value: f64) -> String {
    format!("{value:.1}").trim_end_matches(".0").to_owned()
}

fn windows_value(item: &Window) -> String {
    let mut parts = quantities(item);
    if let Some(used) = item.used_percent {
        parts.insert(
            0,
            format!(
                "{}% used · {}% left",
                percent(used),
                percent(item.remaining_percent().unwrap_or_default())
            ),
        );
    }
    if parts.is_empty() {
        "unavailable".into()
    } else {
        parts.join(" · ")
    }
}

fn windows(snapshot: &Snapshot, view: View, period: Period, zone: &TimeZone) -> String {
    let date = |at| zone.to_datetime(at).strftime("%Y-%m-%d %H:%M").to_string();
    let mut lines = vec![format!("CodeRim · {}", date(snapshot.generated_at))];
    for row in &snapshot.providers {
        lines.push(safe(&row.name));
        if view != View::Limits
            && let Some(local) = &row.local_usage
            && let Some(tokens) = local.totals.get(&period)
        {
            let heading = format!("  {} · This PC", period.as_str());
            if matches!(local.state, State::Unavailable | State::Error) {
                lines.push(format!("{heading} · unavailable"));
            } else {
                let partial = if local.state == State::Partial {
                    " · partial"
                } else {
                    ""
                };
                let stale = if local.stale || local.state == State::Stale {
                    " · stale"
                } else {
                    ""
                };
                lines.push(format!(
                    "{heading}{partial}{stale}  {} tokens",
                    number(tokens.total())
                ));
                lines.push(format!(
                    "  Input {} · Cached {} (in Input) · Output {}",
                    number(tokens.input_tokens),
                    number(tokens.cached_input_tokens),
                    number(tokens.output_tokens)
                ));
            }
        }
        if view != View::Tokens {
            let state = row.limits.state.as_str();
            lines.push(format!(
                "  Limits · {}{}",
                state[..1].to_ascii_uppercase(),
                &state[1..]
            ));
            for item in &row.limits.windows {
                let reset = item
                    .resets_at
                    .map(|at| format!(" · resets {}", date(at)))
                    .unwrap_or_default();
                lines.push(format!(
                    "  {}: {}{reset}",
                    safe(&item.name),
                    safe(&windows_value(item))
                ));
            }
        }
    }
    lines.join("\n")
}

pub fn text(
    snapshot: &Snapshot,
    options: &Options,
    view: View,
    now: Timestamp,
    zone: &TimeZone,
) -> String {
    if options.profile == Profile::Windows {
        return windows(snapshot, view, options.period, zone);
    }
    let terminal = Terminal::new(options);
    snapshot
        .providers
        .iter()
        .map(|p| terminal.mac(p, view, options.period, now))
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_views_report_their_own_state_and_clock() {
        let fixture = include_bytes!("../../../compat/baseline/macos/snapshot.json");
        let mut snapshot = Snapshot::decode(fixture, Profile::Mac).unwrap();
        let now = snapshot.generated_at;
        let row = &mut snapshot.providers[0];
        let terminal = Terminal {
            width: 40,
            color: false,
        };
        let render = |row: &Provider, view| terminal.mac(row, view, Period::Today, now);
        row.limits = Default::default();
        row.local_usage.as_mut().unwrap().updated_at = Some(now);
        for view in [View::Usage, View::Tokens] {
            let text = render(row, view);
            assert!(text.lines().next().unwrap().ends_with("READY"), "{text}");
            assert!(text.contains("1,200 tokens [ready]") && text.contains("Updated 0s ago"));
            assert!(text.lines().all(|line| line.width() <= 40));
            assert!(!text.contains("Check provider settings"));
        }
        let limits = render(row, View::Limits);
        assert!(limits.contains("UNAVAILABLE") && !limits.contains("Updated"));
        assert!(render(row, View::Usage).contains("No account limit reading"));
        let all_time = terminal.mac(row, View::Tokens, Period::AllTime, now);
        assert!(all_time.lines().next().unwrap().ends_with("PARTIAL"));
        assert!(all_time.contains("1,577 tokens [partial]"));

        row.limits.state = State::NeedsAuth;
        assert!(render(row, View::Usage).contains("NEEDSAUTH"));
        assert!(render(row, View::Tokens).contains("READY"));
        row.limits.state = State::Ready;
        row.limits.updated_at = Some(Timestamp::from_second(now.as_second() - 120).unwrap());
        row.local_usage.as_mut().unwrap().state = State::Stale;
        let tokens = render(row, View::Tokens);
        assert!(tokens.contains("STALE") && tokens.contains("Last known"));
        assert!(render(row, View::Limits).contains("Updated 2m ago"));
        row.local_usage = None;
        let missing = render(row, View::Tokens);
        assert!(missing.contains("UNAVAILABLE") && !missing.contains("Updated"));
    }
}
