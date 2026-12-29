//! Commit labels and accessibility values together. Core Animation changes
//! the opacity of the new glyphs, never the measured value or an old document.
use super::*;
use crate::native::settings::motion::animate;

fn metrics(page: &UsagePage) -> Vec<(isize, &Metric)> {
    let mut result = vec![];
    let mut next = -1001;
    for item in page.sections.iter().flat_map(|s| &s.content) {
        match item {
            Item::Metric(metric) => result.push((next, metric)),
            Item::Today(metric, parts) => {
                result.push((next, metric));
                result.extend(
                    parts
                        .iter()
                        .enumerate()
                        .map(|(i, m)| (-2001 - i as isize, m)),
                );
            }
            _ => continue,
        }
        next -= 1;
    }
    result
}

fn charts(page: &UsagePage) -> Vec<&usage::Chart> {
    page.sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Chart(chart) if !chart.points.is_empty() => Some(chart),
            _ => None,
        })
        .collect()
}

fn series_changed(a: &usage::Chart, b: &usage::Chart) -> bool {
    a.scope != b.scope
        || a.unit != b.unit
        || a.style != b.style
        || a.series
            .iter()
            .map(|s| (&s.title, s.selected))
            .ne(b.series.iter().map(|s| (&s.title, s.selected)))
}

impl Settings {
    pub(in crate::native::settings) fn usage_transition(
        &self,
        before: &DesktopState,
        after: &DesktopState,
    ) {
        let (Some(a), Some(b)) = (&before.usage, &after.usage) else {
            return;
        };
        let Some(page) = self
            .scroll
            .documentView()
            .and_then(|v| v.downcast::<Document>().ok())
        else {
            return;
        };
        if a.destination != b.destination
            || before.privacy != after.privacy
            || before.ko != after.ko
            || before.search != after.search
            || before.task_revision != after.task_revision
            || a.account != b.account
            || a.providers.iter().find(|p| p.selected).map(|p| &p.action)
                != b.providers.iter().find(|p| p.selected).map(|p| &p.action)
            || before
                .rings
                .iter()
                .map(|r| (&r.id, r.card.scope))
                .ne(after.rings.iter().map(|r| (&r.id, r.card.scope)))
        {
            return;
        }
        let motion = self.window.isVisible()
            && !after.reduce_motion
            && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        if motion
            && b.refreshing
            && !a.refreshing
            && let Some(icon) = page.viewWithTag(controls::REFRESH_TAG)
        {
            animate(
                &icon,
                ns_string!("transform.rotation.z"),
                0.,
                -std::f64::consts::TAU,
                0.50,
            );
        }
        let old_charts = charts(a);
        let new_charts = charts(b);
        for (i, (plot, chart)) in page
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<Plot>().ok())
            .zip(&new_charts)
            .enumerate()
        {
            let previous = old_charts.get(i);
            if previous.is_some_and(|p| {
                p.unit == Unit::Events
                    && p.title == chart.title
                    && p.series
                        .iter()
                        .map(|s| s.selected)
                        .ne(chart.series.iter().map(|s| s.selected))
            }) {
                page.scrollRectToVisible(plot.frame());
            }
            if motion && previous.is_none_or(|old| series_changed(old, chart)) {
                animate(&plot, ns_string!("opacity"), 0.32, 1., 0.18);
            }
        }
        if !motion
            || a.compact != b.compact
            || a.busy
            || b.busy
            || old_charts.first().map(|c| c.scope) != new_charts.first().map(|c| c.scope)
        {
            return;
        }
        for ((i, old), (tag, new)) in metrics(a).into_iter().zip(metrics(b)) {
            if i != tag
                || old.title != new.title
                || old.compact != new.compact
                || old.value == new.value
            {
                continue;
            }
            let (Some(_), Some(value)) = (old.value, new.value) else {
                continue;
            };
            let Some(field) = page
                .viewWithTag(tag)
                .and_then(|v| v.downcast::<NSTextField>().ok())
            else {
                continue;
            };
            // The page was laid out with this final text, even across a
            // digit-count change. Old layers leave with their document.
            if field.stringValue().to_string() == usage::tokens(value, new.compact) {
                animate(
                    &field,
                    ns_string!("opacity"),
                    0.55,
                    1.,
                    if tag <= -2000 { 0.20 } else { 0.24 },
                );
            }
        }
    }
}
