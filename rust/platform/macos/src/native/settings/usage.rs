//! Native usage controls consume existing rows. Their original commands
//! remain the identity for mouse, keyboard focus and VoiceOver.
use super::*;

mod dashboard;

/// Only commands in these groups have a compact representation. A new
/// action automatically keeps its normal settings row until supported here.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Source,
    Period,
    Range,
    Metric,
    Group,
}

fn kind(row: &Row) -> Option<Kind> {
    if let Some(DesktopAction::Command(command)) = &row.action {
        match command.as_str() {
            "source/claude" | "source/codex" => Some(Kind::Source),
            "range/today" | "range/week" | "range/month" | "range/lifetime" => Some(Kind::Period),
            "range/7" | "range/30" | "range/all" => Some(Kind::Range),
            "conversation/tokens"
            | "conversation/messages"
            | "conversation/tools"
            | "conversation/skills" => Some(Kind::Metric),
            "dimension/model" | "dimension/project" | "dimension/session" | "dimension/day"
            | "dimension/role" => Some(Kind::Group),
            _ => None,
        }
    } else {
        None
    }
}

pub(super) fn displayed_above(model: &DesktopState, row: &Row) -> bool {
    if model.section != Section::Usage || model.reviewing {
        return false;
    }
    if model.usage.is_some() || kind(row).is_some() {
        return true;
    }
    // The first few live limits already have full-size selectable controls,
    // including the same state, status and settings action.
    matches!(&row.action,Some(DesktopAction::SelectProvider(id)) if model.search.is_empty()
        && model.rings.iter().take(3).any(|ring|ring.id==*id && row.title==ring.label &&
            row.detail==format!("{} · {}",ring.detail,ring.state)))
}

impl Page {
    pub(super) fn usage_page(&mut self, model: &DesktopState) {
        if let Some(page) = &model.usage {
            dashboard::render(self, page);
        }
    }

    pub(super) fn usage_overview(&mut self, model: &DesktopState) {
        let rows = |group| {
            model
                .rows
                .iter()
                .filter(|r| kind(r) == Some(group))
                .collect::<Vec<_>>()
        };
        self.choices(&rows(Kind::Source), Kind::Source);
        self.metrics(&rows(Kind::Period));
        self.choices(&rows(Kind::Range), Kind::Range);
        self.choices(&rows(Kind::Metric), Kind::Metric);
        if let Some(chart) = &model.chart {
            self.chart(chart);
        }
        self.choices(&rows(Kind::Group), Kind::Group);
    }

    /// Measure each localized control at the actual text scale. Move a
    /// control to the next line instead of truncating its caption.
    fn choices(&mut self, rows: &[&Row], group: Kind) {
        if rows.is_empty() {
            return;
        }
        let mut fields = Vec::with_capacity(rows.len());
        let mut widest = 0_f64;
        for row in rows {
            let Some(action) = &row.action else { continue };
            let metric;
            let caption = match action {
                DesktopAction::Command(id) if group == Kind::Metric => {
                    let name = match id.as_str() {
                        "conversation/messages" => localized(self.ko, "메시지", "Messages"),
                        "conversation/tools" => localized(self.ko, "도구", "Tools"),
                        "conversation/skills" => localized(self.ko, "스킬", "Skills"),
                        _ => localized(self.ko, "토큰", "Tokens"),
                    };
                    let amount = row.detail.trim_start_matches('✓').trim();
                    metric = if let Ok(value) = amount.replace(',', "").parse::<i64>() {
                        format!("{name}  {}", count(value, amount.len() > 7))
                    } else {
                        name.to_owned()
                    };
                    &metric
                }
                DesktopAction::Command(id) if id == "dimension/role" => {
                    localized(self.ko, "역할", "Roles")
                }
                _ if group == Kind::Source => row.detail.trim_end_matches('✓').trim(),
                _ => &row.title,
            };
            let selected = row.detail.ends_with('✓') || row.detail.starts_with('✓');
            let visible = if selected {
                format!("✓  {caption}")
            } else {
                caption.to_owned()
            };
            let button = Button::new(
                self.mtm,
                &visible,
                NSRect::ZERO,
                Click::Send(action.clone()),
                false,
            );
            button.setButtonType(NSButtonType::PushOnPushOff);
            button.setState(isize::from(selected));
            button.setAccessibilitySelected(selected);
            self.size_button(&button);
            let description = match group {
                Kind::Source => format!("{} · {caption}", row.title),
                Kind::Metric => format!(
                    "{} · {}",
                    row.title,
                    row.detail.trim_start_matches('✓').trim()
                ),
                Kind::Group => {
                    format!("{} · {}", localized(self.ko, "분류", "Group by"), row.title)
                }
                _ => format!("{} · {caption}", localized(self.ko, "기간", "Range")),
            };
            let label = NSString::from_str(&description);
            button.setAccessibilityLabel(Some(&label));
            button.setToolTip(Some(&label));
            // Reserve the selected width for every choice so a click
            // never moves the other controls onto another line.
            if !selected {
                button.setTitle(&NSString::from_str(&format!("✓  {caption}")));
            }
            button.sizeToFit();
            widest = widest.max(button.frame().size.width.ceil() + 8.);
            if !selected {
                button.setTitle(&NSString::from_str(&visible));
            }
            fields.push(button);
        }
        self.y += 8.;
        let max_columns = ((self.width / (widest + 3.)).floor() as usize).clamp(1, fields.len());
        let columns = fields.len().div_ceil(fields.len().div_ceil(max_columns));
        let width = self.width / columns as f64;
        for line in fields.chunks(columns) {
            let height = line
                .iter()
                .map(|b| b.frame().size.height.ceil())
                .fold(28. * self.scale, f64::max);
            for (column, button) in line.iter().enumerate() {
                button.setFrame(rect(
                    Self::PAD + column as f64 * width,
                    self.y,
                    width - 3.,
                    height,
                ));
                self.view.addSubview(button);
            }
            self.y += height + 3.;
        }
    }

    fn metrics(&mut self, rows: &[&Row]) {
        if rows.is_empty() {
            return;
        }
        let mut cells = Vec::with_capacity(rows.len());
        let mut required_width = 0_f64;
        let mut heading_height = 0_f64;
        let mut amount_height = 0_f64;
        for row in rows {
            let title = label(
                self.mtm,
                &row.title,
                &NSFont::systemFontOfSize(12. * self.scale),
                &NSColor::secondaryLabelColor(),
            );
            let amount = label(
                self.mtm,
                &row.detail,
                &NSFont::monospacedDigitSystemFontOfSize_weight(19. * self.scale, 0.23),
                &NSColor::labelColor(),
            );
            for field in [&title, &amount] {
                field.setAlignment(NSTextAlignment::Center);
                field.setAccessibilityElement(false);
                field.sizeToFit();
                required_width = required_width.max(field.frame().size.width.ceil() + 12.);
            }
            heading_height = heading_height.max(title.frame().size.height.ceil());
            amount_height = amount_height.max(amount.frame().size.height.ceil());
            cells.push((title, amount, row));
        }
        if required_width > self.width {
            for row in rows {
                self.row(row);
            }
            return;
        }
        let columns = [4, 2, 1]
            .into_iter()
            .find(|&n| n <= rows.len() && required_width * n as f64 <= self.width)
            .unwrap_or(1);
        let width = self.width / columns as f64;
        self.y += 3.;
        for line in cells.chunks(columns) {
            let height = heading_height + amount_height + 14.;
            for (i, (title, amount, row)) in line.iter().enumerate() {
                let x = Self::PAD + i as f64 * width;
                title.setFrame(rect(x, self.y + 6., width, heading_height));
                amount.setFrame(rect(x, self.y + 8. + heading_height, width, amount_height));
                self.view.addSubview(title);
                self.view.addSubview(amount);
                if let Some(action) = &row.action {
                    let button = Button::new(
                        self.mtm,
                        "",
                        rect(x, self.y, width, height),
                        Click::Send(action.clone()),
                        false,
                    );
                    button.overlay();
                    let label = NSString::from_str(&format!(
                        "{} · {} {}",
                        row.title,
                        row.detail,
                        localized(self.ko, "토큰", "tokens")
                    ));
                    button.setAccessibilityLabel(Some(&label));
                    button.setToolTip(Some(&label));
                    self.view.addSubview(&button);
                }
            }
            self.y += height;
        }
    }
}
