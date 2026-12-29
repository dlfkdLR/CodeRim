//! Only reached from the explicit synthetic flow. The visible values are
//! loaded through the engine's actual store, account and privacy boundaries.
use super::*;
use crate::native::chart::Plot;
use coderim_presentation::usage::{Item, PlotStyle, Unit};

pub(super) fn verify(shell: &Shell, action: &DesktopAction) -> Result<(), String> {
    let DesktopAction::Command(command) = action else {
        return Ok(());
    };
    let model = shell.model.borrow();
    let Some(page) = &model.usage else {
        return Ok(());
    };
    let charts: Vec<_> = page
        .sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Chart(c) => Some(c),
            _ => None,
        })
        .collect();
    let window = &shell.settings.window;
    let scroll = &shell.settings.scroll;
    let document = || scroll.documentView().ok_or("Missing Usage document");
    for (plot, c) in document()?
        .subviews()
        .iter()
        .filter_map(|v| v.downcast::<Plot>().ok())
        .zip(&charts)
    {
        require(
            plot.subviews().count() == c.points.len(),
            "Missing chart intervals",
        )?;
        if command == "source/codex" && c.unit == Unit::Tokens && c.style == PlotStyle::Stacked {
            let controls = plot.subviews();
            let first = controls.firstObject().ok_or("Missing first interval")?;
            require(
                window.makeFirstResponder(Some(&first)),
                "Cannot focus an interval",
            )?;
            let symbol = ns_string!("\u{f703}");
            let key=NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(),0.,0,None,symbol,symbol,false,124
            ).ok_or("Missing right-arrow key")?;
            first.keyDown(&key);
            require(
                window
                    .firstResponder()
                    .and_then(|v| v.downcast::<crate::native::button::Button>().ok())
                    .is_some_and(|b| b.sends(&DesktopAction::Command("bucket/1".into()))),
                "Right arrow did not focus next interval",
            )?;
            window.makeFirstResponder(None);
        }
        for (target, entry) in plot.subviews().iter().zip(&c.points) {
            require(
                target
                    .accessibilityLabel()
                    .is_some_and(|s| s.to_string() == entry.description)
                    && target
                        .toolTip()
                        .is_some_and(|s| s.to_string() == entry.description)
                    && target.isAccessibilitySelected() == entry.selected,
                "Chart labels or selection differ from the engine",
            )?;
        }
    }
    if command.starts_with("usage/activity/") {
        require(
            charts.iter().filter(|c| c.unit == Unit::Events).count() == 3,
            "Missing activity panels",
        )?;
        require(
            charts
                .iter()
                .flat_map(|c| &c.points)
                .any(|p| p.action.as_ref() == Some(action) && p.selected)
                || charts
                    .iter()
                    .flat_map(|c| &c.series)
                    .any(|s| s.action.as_ref() == Some(action) && s.selected),
            "Activity selection ignored",
        )?;
    }
    let id = match command.as_str() {
        "source/codex" => {
            let graph = charts.first().ok_or("Missing usage graph")?;
            require(
                graph
                    .points
                    .last()
                    .is_some_and(|p| p.values.as_deref() == Some(&[600, 400, 200])),
                "Usage stack does not conserve tokens",
            )?;
            require(
                charts.iter().any(|c| c.style == PlotStyle::Lines),
                "Missing model lines",
            )?;
            "analytics"
        }
        "usage/open/today" => {
            require(
                charts.len() >= 2
                    && charts[0].points.len() == charts[1].points.len()
                    && charts[1].unit == Unit::UsdNanos
                    && charts[0]
                        .points
                        .iter()
                        .zip(&charts[1].points)
                        .all(|(a, b)| a.axis == b.axis && a.action == b.action),
                "Token and price plots must share an axis",
            )?;
            "today"
        }
        "usage/overview" => "overview",
        "usage/limits" => "limits",
        _ => return Ok(()),
    };
    let content = window.contentView().ok_or("Missing content")?;
    let previous = content.bounds().size;
    window.setContentSize(NSSize::new(464., 380.));
    shell.settings.render_scaled(&model, true, 1.5);
    content.layoutSubtreeIfNeeded();
    let compact = document()?;
    let width = scroll.contentSize().width;
    for v in compact.subviews().iter() {
        if v.isHidden() {
            continue;
        }
        let f = v.frame();
        require(
            f.origin.x >= -1.
                && f.origin.x + f.size.width <= width + 1.
                && f.origin.y >= -1.
                && f.origin.y + f.size.height <= compact.frame().size.height + 1.,
            "Usage at 150% extends outside the document",
        )?;
        if let Some(field) = v.downcast_ref::<NSTextField>() {
            let h = field.sizeThatFits(NSSize::new(f.size.width, 10000.)).height;
            if h > f.size.height + 1. {
                return Err(format!(
                    "Clipped synthetic usage text in {id} at 150% ({h} > {}): {}",
                    f.size.height,
                    field.stringValue()
                ));
            }
        }
    }
    capture(&content, &format!("flow-usage-{id}-compact.png"))?;
    window.setContentSize(previous);
    shell.settings.render(&model, true);
    Ok(())
}

mod tracking;
pub(super) use tracking::tracking;
