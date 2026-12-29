use super::*;

fn axis(n: i128, unit: Unit) -> String {
    if unit != Unit::UsdNanos {
        return i64::try_from(n)
            .map_or_else(|_| format!("{:.1e}", n as f64), |n| usage::tokens(n, true));
    }
    let usd = n as f64 * 1e-9;
    if n == 0 {
        "$0".into()
    } else if n < 1_000_000 {
        format!("${usd:.1e}")
    } else if n < 100_000_000 {
        format!("${usd:.4}")
    } else if n < 1_000_000_000_000 {
        format!("${usd:.2}")
    } else {
        format!(
            "${}",
            usage::tokens(i64::try_from(n / 1_000_000_000).unwrap_or(i64::MAX), true)
        )
    }
}

impl Canvas<'_> {
    fn tick(&self, title: &str) -> Retained<NSTextField> {
        let field = label(
            self.p.mtm,
            title,
            &NSFont::monospacedDigitSystemFontOfSize_weight(10.5 * self.p.scale, 0.),
            &NSColor::secondaryLabelColor(),
        );
        field.setAccessibilityElement(false);
        field.sizeToFit();
        field
    }
    pub(super) fn plot(&mut self, chart: &usage::Chart) {
        let n = chart.points.len();
        if n == 0 {
            self.note(localized(
                self.p.ko,
                "이 기간에는 기록이 없습니다.",
                "No records for this period.",
            ));
            return;
        }
        // Keep both time axes visible in a standard detail window.
        let h = match chart.style {
            usage::PlotStyle::Stacked | usage::PlotStyle::Cost if self.paired_chart => {
                (84. * self.p.scale).ceil()
            }
            // The chart reserves 4pt for each endpoint. 174pt of active
            // height keeps the baseline aligned with the Swift 7-day card.
            usage::PlotStyle::Stacked => 182.,
            usage::PlotStyle::Lines => 160.,
            usage::PlotStyle::Cost => 138.,
        };
        let side = (72. * self.p.scale).min(self.width * 0.36);
        let (left, top, w) = (self.x + side, self.p.y, self.width - side);
        let plot = Plot::usage(self.p.mtm, chart, rect(left, top, w, h));
        plot.setToolTip(Some(&NSString::from_str(&chart.title)));
        self.p.view.addSubview(&plot);
        let (max, divisions) = chart::scale(chart);
        for i in 0..=divisions {
            let value = max / divisions * i + (max % divisions * i + divisions / 2) / divisions;
            let field = self.tick(&axis(value, chart.unit));
            let size = field.frame().size;
            let available = side - 6.;
            if size.width > available {
                field.setFont(Some(&NSFont::systemFontOfSize(
                    (10.5 * self.p.scale * available / size.width).max(9.),
                )));
            }
            field.setAlignment(NSTextAlignment::Right);
            let y = top + h - 4. - (h - 8.) * i as f64 / divisions as f64 - size.height * 0.5;
            field.setFrame(rect(self.x, y, available, size.height));
            self.p.view.addSubview(&field);
        }
        self.p.y = top + h + 5.;
        // Reserve ticks by meaning before filling gaps. Narrow windows
        // still show the selected date, then both endpoints and the midpoint.
        let mut bottom = self.p.y;
        let step = w / n as f64;
        let mut occupied = Vec::new();
        let priority = chart
            .points
            .iter()
            .position(|p| p.selected)
            .into_iter()
            .chain([0, n - 1, n / 2])
            .chain(0..n);
        for i in priority {
            let point = &chart.points[i];
            let field = self.tick(&point.axis);
            let size = field.frame().size;
            let width = size.width.min(w);
            let x = (left + step * (i as f64 + 0.5) - width / 2.)
                .clamp(left, (left + w - width).max(left));
            if occupied
                .iter()
                .any(|&(start, end)| x < end + 7. && x + width + 7. > start)
            {
                continue;
            }
            occupied.push((x, x + width));
            if point.selected {
                field.setTextColor(Some(&NSColor::labelColor()));
                field.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                    10.5 * self.p.scale,
                    0.27,
                )));
            }
            field.setFrame(rect(x, self.p.y, width, size.height));
            self.p.view.addSubview(&field);
            bottom = bottom.max(self.p.y + size.height);
        }
        self.p.y = bottom;
    }

    pub(super) fn share(&mut self, series: &[Series]) {
        let mut left = self.x;
        for item in series {
            let width = (self.width * item.share.unwrap_or(0.)).min(self.x + self.width - left);
            if width <= 0. {
                continue;
            }
            self.fill(
                rect(left, self.p.y, (width - 1.).max(1.), 11.),
                &tint(item.tint),
                4.,
            );
            left += width;
        }
        self.p.y += 24.;
        self.legend(series);
    }

    pub(super) fn legend(&mut self, series: &[Series]) {
        let columns = (self.width / (148. * self.p.scale)).floor().clamp(1., 3.) as usize;
        let step = (self.width + 12.) / columns as f64;
        for (i, entries) in series.chunks(columns).enumerate() {
            if i > 0 {
                self.p.y += 12.;
            }
            let mut bottom = self.p.y;
            for (j, entry) in entries.iter().enumerate() {
                let top = self.p.y;
                let x = self.x + step * j as f64;
                let shown = if entry.selected {
                    format!("✓  {}", entry.title)
                } else {
                    entry.title.clone()
                };
                let color = if entry.selected {
                    NSColor::controlAccentColor()
                } else {
                    NSColor::labelColor()
                };
                let title = self.p.wrapped(
                    &shown,
                    12.,
                    0.24,
                    &color,
                    rect(x + 10., top, step - 22., 16. * self.p.scale),
                );
                let percentage = entry
                    .share
                    .map_or_else(String::new, |portion| format!(" · {:.1}%", 100. * portion));
                let details = format!("{}{percentage}", usage::tokens(entry.count, self.compact));
                let field = self.p.wrapped(
                    &details,
                    12.,
                    0.,
                    &NSColor::secondaryLabelColor(),
                    rect(
                        x + 10.,
                        top + title.frame().size.height + 1.,
                        step - 22.,
                        16. * self.p.scale,
                    ),
                );
                let h = title.frame().size.height + field.frame().size.height + 1.;
                let exact = format!(
                    "{} · {}{percentage}",
                    entry.title,
                    count(entry.count, false)
                );
                let caption = NSString::from_str(&exact);
                field.setToolTip(Some(&caption));
                field.setAccessibilityLabel(Some(&caption));
                field.setAccessibilityElement(entry.action.is_none());
                title.setAccessibilityElement(false);
                self.fill(
                    rect(x, top + 1., 3., (h - 2.).min(34. * self.p.scale)),
                    &tint(entry.tint),
                    1.5,
                );
                if let Some(action) = &entry.action {
                    self.overlay(
                        action,
                        &exact,
                        rect(x, top - 3., step - 12., h + 6.),
                        entry.selected,
                    );
                }
                bottom = bottom.max(top + h);
            }
            self.p.y = bottom;
        }
    }
}
