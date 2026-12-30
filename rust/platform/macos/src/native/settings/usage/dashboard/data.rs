use super::*;

fn digits(size: f64) -> Retained<NSFont> {
    let font = NSFont::monospacedDigitSystemFontOfSize_weight(size, 0.3);
    // SAFETY: AppKit exports the static rounded system-design descriptor.
    font.fontDescriptor()
        .fontDescriptorWithDesign(unsafe { objc2_app_kit::NSFontDescriptorSystemDesignRounded })
        .and_then(|descriptor| NSFont::fontWithDescriptor_size(&descriptor, size))
        .unwrap_or(font)
}

fn value(metric: &Metric, compact: bool) -> String {
    metric
        .value
        .map_or_else(|| "—".into(), |n| usage::tokens(n, compact))
}

impl Canvas<'_> {
    pub(super) fn metric(&mut self, metric: &Metric, points: f64) {
        self.place_metric(metric, points, false);
    }

    fn place_metric(&mut self, metric: &Metric, points: f64, note_in_heading: bool) {
        let top = self.p.y;
        let caption = value(metric, metric.compact);
        let small = points <= 20.;
        let mut size = points * self.p.scale;
        let amount = label(self.p.mtm, &caption, &digits(size), &NSColor::labelColor());
        let reading = if metric.value.is_some() {
            value(metric, false)
        } else {
            localized(self.p.ko, "확인된 기록 없음", "No verified records").into()
        };
        let mut accessible = format!("{} · {reading}", metric.title);
        if small && metric.value.is_some() {
            accessible.push_str(localized(self.p.ko, " 토큰", " tokens"));
        }
        if small && !metric.note.is_empty() {
            accessible.push_str(" · ");
            accessible.push_str(&metric.note);
        }
        let accessible = NSString::from_str(&accessible);
        let arrow = if metric.action.is_some() { 20. } else { 0. };
        amount.setToolTip(Some(&accessible));
        amount.setAccessibilityLabel(Some(&accessible));
        amount.setAccessibilityElement(metric.action.is_none());
        amount.sizeToFit();
        let available = (self.width - arrow).max(40.);
        if amount.frame().size.width > available {
            size = (size * available / amount.frame().size.width)
                .floor()
                .max(13.);
            amount.setFont(Some(&digits(size)));
            amount.sizeToFit();
        }
        let width = amount.frame().size.width.ceil().min(available);
        let height = amount.frame().size.height.ceil();
        let mut chevron = self.x + self.width - arrow;
        if small {
            let natural = label_width(self.p.mtm, &metric.title, 12. * self.p.scale, 0.);
            chevron = chevron.min(self.x + width.max(natural) + 4.);
            let title = self.text(&metric.title, 12., 0., &NSColor::secondaryLabelColor());
            title.setAccessibilityElement(false);
            self.p.y += 3.;
        } else {
            amount.setTag(self.metric_tag);
            self.metric_tag -= 1;
        }
        amount.setFrame(rect(self.x, self.p.y, width, height));
        self.p.view.addSubview(&amount);
        let left = self.x + width + 8.;
        let room = self.width - width - 8. - arrow;
        let mut next = self.p.y + height;
        if !small {
            let natural = label_width(self.p.mtm, &metric.title, 13. * self.p.scale, 0.);
            let inline = room >= natural;
            let x = if inline { left } else { self.x };
            let y = if inline {
                next - 18. * self.p.scale - (size * 0.11)
            } else {
                next
            };
            let field = self.p.wrapped(
                &metric.title,
                13.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(
                    x,
                    y,
                    if inline { natural } else { self.width - arrow },
                    18. * self.p.scale,
                ),
            );
            field.setAccessibilityElement(false);
            if inline {
                chevron = chevron.min(left + natural + 6.);
            }
            next = next.max(y + field.frame().size.height);
        }
        self.p.y = next;
        if metric.action.is_some() {
            self.symbol(
                "chevron.right",
                rect(chevron, top + (next - top - 16.) * 0.5, 16., 16.),
                &NSColor::secondaryLabelColor(),
            );
        }
        if let Some(action) = &metric.action {
            self.overlay(
                action,
                &accessible.to_string(),
                rect(self.x, top, self.width, next - top),
                false,
            );
        }
        if !note_in_heading && !metric.note.is_empty() {
            self.p.y += 4.;
            let note = self.text(&metric.note, 12., 0., &NSColor::secondaryLabelColor());
            if small {
                note.setAccessibilityElement(false);
            }
        }
    }

    pub(super) fn today(&mut self, total: &Metric, breakdown: &[Metric]) {
        let (x, y, width) = (self.x, self.p.y, self.width);
        let scale = self.p.scale;
        let mut parts = Vec::new();
        let mut required = 0_f64;
        for (i, part) in breakdown.iter().enumerate() {
            let title = label(
                self.p.mtm,
                &part.title,
                &NSFont::systemFontOfSize(12. * scale),
                &NSColor::secondaryLabelColor(),
            );
            title.setAccessibilityElement(false);
            title.sizeToFit();
            let detail = label(
                self.p.mtm,
                &value(part, part.compact),
                &NSFont::monospacedDigitSystemFontOfSize_weight(13. * scale, 0.2),
                &NSColor::labelColor(),
            );
            let exact = NSString::from_str(&format!("{} · {}", part.title, value(part, false)));
            detail.setToolTip(Some(&exact));
            detail.setTag(-2001 - i as isize);
            detail.setAccessibilityLabel(Some(&exact));
            detail.sizeToFit();
            required = required.max(title.frame().size.width + detail.frame().size.width + 12.);
            parts.push((title, detail));
        }
        let gap = (width * 0.055).clamp(16., 40.);
        let left = (width * 0.49).min(width - gap - required);
        let amount = label(
            self.p.mtm,
            &value(total, total.compact),
            &digits(25. * scale),
            &NSColor::labelColor(),
        );
        amount.sizeToFit();
        // Keep figures beside the total when they fit, even on a compact
        // window. Let the total use the full page for long, exact numbers.
        let inline =
            !parts.is_empty() && left >= (145. * scale).max(amount.frame().size.width + 20.);
        if inline {
            self.width = left;
        }
        self.metric(total, 42.);
        let bottom = self.p.y;
        if inline {
            self.x = x + left + gap;
            self.width = width - left - gap;
            self.p.y = y;
        } else if !parts.is_empty() {
            self.p.y += 8.;
        }
        for (i, (title, detail)) in parts.into_iter().enumerate() {
            if i > 0 {
                self.p.y += 5.;
            }
            let a = title.frame().size;
            let b = detail.frame().size;
            let stacked = a.width + b.width + 8. > self.width;
            title.setFrameOrigin(NSPoint::new(self.x, self.p.y));
            detail.setFrameOrigin(if stacked {
                NSPoint::new(self.x, self.p.y + a.height)
            } else {
                NSPoint::new(self.x + self.width - b.width, self.p.y)
            });
            self.p.view.addSubview(&title);
            self.p.view.addSubview(&detail);
            self.p.y += if stacked {
                a.height + b.height
            } else {
                a.height.max(b.height)
            };
        }
        self.p.y = self.p.y.max(bottom);
        (self.x, self.width) = (x, width);
    }
    pub(super) fn history(&mut self, metrics: &[Metric]) {
        if metrics.is_empty() {
            return;
        }
        let (x, width) = (self.x, self.width);
        let note_in_heading = Metric::shared_note(metrics).is_some();
        let cell = (width + 14.) / metrics.len() as f64 - 14.;
        let fits = metrics.iter().all(|m| {
            let title = label_width(self.p.mtm, &m.title, 12. * self.p.scale, 0.);
            let number = label(
                self.p.mtm,
                &value(m, m.compact),
                &digits(16. * self.p.scale),
                &NSColor::labelColor(),
            );
            number.sizeToFit();
            let arrow = if m.action.is_some() { 20. } else { 0. };
            title.max(number.frame().size.width) + arrow <= cell
        });
        let columns = if fits { metrics.len() } else { 1 };
        let step = (width + 14.) / columns as f64;
        for (i, row) in metrics.chunks(columns).enumerate() {
            if i > 0 {
                self.p.y += 10.;
            }
            let mut bottom = self.p.y;
            let top = self.p.y;
            for (j, metric) in row.iter().enumerate() {
                self.p.y = top;
                self.x = x + step * j as f64;
                self.width = step - 14.;
                self.place_metric(metric, 20., note_in_heading);
                bottom = bottom.max(self.p.y);
            }
            self.p.y = bottom;
        }
        (self.x, self.width) = (x, width);
    }
    fn pair(
        &mut self,
        title: &str,
        detail: &str,
        link: bool,
    ) -> (Retained<NSTextField>, Retained<NSTextField>) {
        let stacked = self.width < 172. * self.p.scale
            || (self.width < 260. * self.p.scale
                && title.chars().count() + detail.chars().count() > 36);
        let (x, y, w) = (self.x, self.p.y, self.width);
        let label = if link {
            NSColor::controlAccentColor()
        } else {
            NSColor::labelColor()
        };
        let short = detail.is_empty();
        let width = if stacked || short {
            w
        } else {
            // A short window name or unit should leave space for a
            // bilingual reading before either side needs to wrap.
            let name = label_width(
                self.p.mtm,
                title,
                13. * self.p.scale,
                if link { 0.2 } else { 0. },
            );
            name.min(w * 0.48 - 4.).max(1.)
        };
        let left = self.p.wrapped(
            title,
            13.,
            if link { 0.2 } else { 0. },
            &label,
            rect(x, y, width, 18. * self.p.scale),
        );
        self.p.y += left.frame().size.height;
        let (dx, dy, dw) = if stacked || short {
            (x, self.p.y, w)
        } else {
            (x + width + 8., y, w - width - 8.)
        };
        let right = self.p.wrapped(
            detail,
            12.,
            0.,
            &NSColor::secondaryLabelColor(),
            rect(dx, dy, dw, 17. * self.p.scale),
        );
        if !stacked {
            right.setAlignment(NSTextAlignment::Right);
        }
        if short {
            right.setHidden(true);
        } else {
            self.p.y = self.p.y.max(dy + right.frame().size.height);
        }
        (left, right)
    }
    pub(super) fn row(&mut self, row: &Row) {
        let top = self.p.y;
        let (title, detail) = self.pair(&row.title, &row.detail, row.action.is_some());
        if let Some(action) = &row.action {
            title.setAccessibilityElement(false);
            detail.setAccessibilityElement(false);
            let text = format!("{} · {}", row.title, row.detail);
            self.overlay(
                action,
                &text,
                rect(self.x, top - 3., self.width, self.p.y - top + 6.),
                false,
            );
        }
    }
    pub(super) fn limit(&mut self, limit: &usage::Limit) {
        let (title, reading) = self.pair(&limit.title, &limit.reading, false);
        reading.setAccessibilityElement(false);
        let description = [&limit.title, &limit.reading, &limit.reset, &limit.pace]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        title.setAccessibilityLabel(Some(&NSString::from_str(&description)));
        if let Some(left) = limit.remaining {
            self.p.y += 6.;
            let tint = if limit.stale {
                NSColor::systemGrayColor()
            } else if left <= 10. {
                NSColor::systemRedColor()
            } else if left <= 25. {
                NSColor::systemOrangeColor()
            } else {
                NSColor::controlAccentColor()
            };
            self.bar(self.x, self.p.y, self.width, 8., left * 0.01, &tint);
            self.p.y += 8.;
        }
        let details = [&limit.reset, &limit.pace]
            .into_iter()
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        if !details.is_empty() {
            self.p.y += 5.;
            self.text(&details, 12., 0., &NSColor::secondaryLabelColor())
                .setAccessibilityElement(false);
        }
        self.p.y += 6.;
    }
    fn bar(&self, x: f64, y: f64, width: f64, h: f64, share: f64, tint: &NSColor) {
        self.fill(
            rect(x, y, width, h),
            &NSColor::labelColor().colorWithAlphaComponent(0.09),
            h / 2.,
        );
        if share > 0. {
            self.fill(rect(x, y, width * share.min(1.), h), tint, h / 2.);
        }
    }
    pub(super) fn ranking(&mut self, rows: &[Rank]) {
        for (index, row) in rows.iter().enumerate() {
            if index > 0 {
                self.line();
            }
            let top = self.p.y;
            self.p.y += 9.;
            let (x, width) = (self.x, self.width);
            let color = tint(row.tint.unwrap_or(0));
            let indent = if row.expanded.is_some() {
                20.
            } else if row.tint.is_some() {
                11.
            } else {
                0.
            };
            let drill = row.action.is_some() && row.expanded.is_none();
            let trailing = if drill { 19. } else { 0. };
            let side = width > 264. * self.p.scale;
            let aside = if side {
                (width * 0.36).min(176. * self.p.scale)
            } else {
                0.
            };
            self.x += indent;
            self.width -= indent + aside + trailing;
            let title = self.text(&row.title, 13., 0.25, &NSColor::labelColor());
            if let Some(expanded) = row.expanded {
                self.symbol(
                    if expanded {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    rect(x, top + 10., 14., 16. * self.p.scale),
                    &NSColor::secondaryLabelColor(),
                );
            } else if row.tint.is_some() {
                self.fill(
                    rect(x, top + 10., 3., title.frame().size.height),
                    &color,
                    1.5,
                );
            }
            if !row.subtitle.is_empty() {
                self.p.y += 3.;
                let field = self.text(&row.subtitle, 12., 0., &NSColor::secondaryLabelColor());
                field.setAccessibilityElement(row.action.is_none());
            }
            let mut bottom = self.p.y;
            (self.x, self.width) = (x, width);
            let right = x + width - trailing;
            let w = if side {
                aside - 8.
            } else {
                width - indent - trailing
            };
            let y = if side { top + 9. } else { bottom + 4. };
            let amount = self.p.wrapped(
                &usage::tokens(row.count, self.compact),
                13.,
                0.24,
                &NSColor::labelColor(),
                rect(right - w, y, w, 18. * self.p.scale),
            );
            amount.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                13. * self.p.scale,
                0.24,
            )));
            let number_h = fit_label(&amount, w, 18. * self.p.scale);
            amount.setFrameSize(NSSize::new(w, number_h));
            amount.setAlignment(NSTextAlignment::Right);
            let exact = format!(
                "{} {}",
                count(row.count, false),
                localized(
                    self.p.ko,
                    "토큰",
                    if row.count == 1 { "token" } else { "tokens" }
                ),
            );
            amount.setToolTip(Some(&NSString::from_str(&exact)));
            amount.setAccessibilityLabel(Some(&NSString::from_str(&exact)));
            let mut end = y + amount.frame().size.height;
            let mut description = [&row.title, &row.subtitle, &exact]
                .into_iter()
                .filter(|s| !s.is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(" · ");
            if row.share >= 0. {
                let percent = format!("{:.1}%", row.share * 100.);
                description += &format!(" · {percent}");
                let percent_w = (62. * self.p.scale).min(w);
                let share = self.p.wrapped(
                    &percent,
                    11.,
                    0.,
                    &NSColor::secondaryLabelColor(),
                    rect(right - percent_w, end, percent_w, 15. * self.p.scale),
                );
                share.setAlignment(NSTextAlignment::Right);
                share.setAccessibilityElement(row.action.is_none());
                let bar_w = (w - percent_w - 6.).clamp(1., 44.);
                if bar_w >= 10. {
                    self.bar(
                        right - percent_w - bar_w - 4.,
                        end + share.frame().size.height * 0.5 - 2.5,
                        bar_w,
                        5.,
                        row.share,
                        &color,
                    );
                }
                end += share.frame().size.height;
            }
            bottom = bottom.max(end);
            self.p.y = bottom + 9.;
            if let Some(action) = &row.action {
                if drill {
                    self.symbol(
                        "chevron.right",
                        rect(right + 4., (top + self.p.y) * 0.5 - 8., 14., 16.),
                        &NSColor::secondaryLabelColor(),
                    );
                }
                title.setAccessibilityElement(false);
                amount.setAccessibilityElement(false);
                let frame = rect(x, top, width, self.p.y - top);
                if let Some(expanded) = row.expanded {
                    self.disclosure_button(action, &description, frame, expanded);
                } else {
                    self.overlay(action, &description, frame, false);
                }
            }
            if !row.detail.is_empty() {
                let start = self.p.y;
                self.x += 15.;
                self.width -= 15.;
                for item in &row.detail {
                    self.item(item);
                    self.p.y += 8.;
                }
                self.fill(
                    rect(x + 3., start, 2., self.p.y - start - 8.),
                    &NSColor::separatorColor(),
                    1.,
                );
                (self.x, self.width) = (x, width);
                self.p.y += 6.;
            }
        }
    }
}
