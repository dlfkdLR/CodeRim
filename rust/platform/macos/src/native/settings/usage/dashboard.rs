//! The Usage pane is a responsive document of native AppKit controls. Values
//! and actions arrive together from the desktop engine.
use super::*;
use crate::native::chart::{self, Plot, tint};
use coderim_presentation::usage::{
    self, Choice, Item, Metric, Picker, Rank, Series, Unit, UsagePage,
};
use objc2_app_kit::{NSImage, NSPopUpButton, NSSegmentedControl, NSSwitch, NSWorkspace};

mod controls;
mod data;
mod plots;
mod transition;

fn label_width(mtm: MainThreadMarker, text: &str, points: f64, weight: f64) -> f64 {
    let field = label(
        mtm,
        text,
        &NSFont::systemFontOfSize_weight(points, weight),
        &NSColor::labelColor(),
    );
    field.sizeToFit();
    field.frame().size.width.ceil()
}

struct Canvas<'a> {
    p: &'a mut Page,
    x: f64,
    width: f64,
    metric_tag: isize,
    compact: bool,
    identifier_tag: isize,
    paired_chart: bool,
}

pub(super) fn render(p: &mut Page, page: &UsagePage) {
    let full = p.width + Page::PAD * 2.;
    let width = (full.min(960.) - 48.).max(120.);
    let mut canvas = Canvas {
        p,
        x: (full - width) * 0.5,
        width,
        metric_tag: -1001,
        compact: page.compact,
        identifier_tag: -3001,
        paired_chart: false,
    };
    canvas.header(page);
    for block in &page.sections {
        canvas.section(block);
    }
}

impl Canvas<'_> {
    fn backdrop(&self, radius: f64, alpha: f64) -> Retained<NSView> {
        let view = NSView::new(self.p.mtm);
        let workspace = NSWorkspace::sharedWorkspace();
        let contrast = workspace.accessibilityDisplayShouldIncreaseContrast();
        let fill = if workspace.accessibilityDisplayShouldReduceTransparency() {
            NSColor::controlBackgroundColor()
        } else {
            NSColor::labelColor().colorWithAlphaComponent(alpha)
        };
        color(&view, &fill, radius);
        if let Some(layer) = view.layer() {
            layer.setBorderWidth(if contrast { 1.5 } else { 0.75 });
            layer.setBorderColor(Some(
                &NSColor::labelColor()
                    .colorWithAlphaComponent(if contrast { 0.42 } else { 0.08 })
                    .CGColor(),
            ));
        }
        self.p.view.addSubview(&view);
        view
    }
    fn fill(&self, area: NSRect, tint: &NSColor, radius: f64) {
        let view = NSView::initWithFrame(NSView::alloc(self.p.mtm), area);
        color(&view, tint, radius);
        view.setAccessibilityElement(false);
        self.p.view.addSubview(&view);
    }
    fn line(&self) {
        self.fill(
            rect(self.x, self.p.y, self.width, 1.),
            &NSColor::separatorColor().colorWithAlphaComponent(0.4),
            0.,
        );
    }
    fn text(
        &mut self,
        text: &str,
        size: f64,
        weight: f64,
        color: &NSColor,
    ) -> Retained<NSTextField> {
        let field = self.p.wrapped(
            text,
            size,
            weight,
            color,
            rect(self.x, self.p.y, self.width, (size + 4.) * self.p.scale),
        );
        self.p.y += field.frame().size.height;
        field
    }
    fn note(&mut self, text: &str) {
        if !text.is_empty() {
            self.text(text, 12., 0., &NSColor::secondaryLabelColor());
        }
    }
    fn overlay(
        &self,
        action: &DesktopAction,
        title: &str,
        frame: NSRect,
        selected: bool,
    ) -> Retained<Button> {
        let button = Button::new(self.p.mtm, "", frame, Click::Send(action.clone()), false);
        button.overlay();
        button.track_fill();
        let caption = NSString::from_str(title);
        button.setToolTip(Some(&caption));
        button.setAccessibilityLabel(Some(&caption));
        button.setAccessibilitySelected(selected);
        self.p.view.addSubview(&button);
        button
    }
    fn symbol(&self, symbol: &str, area: NSRect, tint: &NSColor) {
        if let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str(symbol),
            None,
        ) {
            let view = NSImageView::imageViewWithImage(&icon, self.p.mtm);
            view.setFrame(area);
            view.setContentTintColor(Some(tint));
            view.setAccessibilityElement(false);
            self.p.view.addSubview(&view);
        }
    }
    fn inset(&mut self, delta: f64) {
        self.x += delta;
        self.width -= delta * 2.;
    }
    fn heading(&mut self, block: &usage::Section) {
        if block.title.is_empty() {
            self.note(&block.subtitle);
            return;
        }
        let top = self.p.y;
        let title = self.text(&block.title, 14., 0.30, &NSColor::labelColor());
        // SAFETY: This immutable role is defined for static AppKit headings.
        title.setAccessibilityRole(Some(unsafe { objc2_app_kit::NSAccessibilityHeadingRole }));
        if block.subtitle.is_empty() {
            return;
        }
        let end = self.p.y;
        if !block.card || self.width < 430. {
            let natural = label_width(self.p.mtm, &block.title, 14. * self.p.scale, 0.3);
            let room = self.width - natural - 8.;
            if room >= label_width(self.p.mtm, &block.subtitle, 12. * self.p.scale, 0.) {
                title.setFrameSize(NSSize::new(natural, end - top));
                let scope = self.p.wrapped(
                    &block.subtitle,
                    12.,
                    0.,
                    &NSColor::secondaryLabelColor(),
                    rect(
                        self.x + natural + 8.,
                        top + self.p.scale,
                        room,
                        16. * self.p.scale,
                    ),
                );
                self.p.y = end.max(scope.frame().origin.y + scope.frame().size.height);
                return;
            }
        }
        self.p.y += 2.;
        self.note(&block.subtitle);
    }

    fn section(&mut self, block: &usage::Section) {
        self.paired_chart = block
            .content
            .iter()
            .any(|v| matches!(v,Item::Chart(chart) if chart.style == usage::PlotStyle::Cost));
        let top = self.p.y;
        let narrow = self.width < 430.;
        let inset = if narrow { 12. } else { 18. };
        if matches!(block.content.first(), Some(Item::History(_))) {
            self.line();
            self.p.y += if narrow { 10. } else { 14. };
        }
        let background = block.card.then(|| self.backdrop(14., 0.04));
        if block.card {
            self.p.y += inset;
            self.inset(inset);
        }
        let y = self.p.y;
        let has_heading = !block.title.is_empty() || !block.subtitle.is_empty();
        let reserved = self.controls(&block.controls, has_heading);
        let controls_bottom = self.p.y;
        let (x, width) = (self.x, self.width);
        if let Some(room) = reserved {
            self.width = room;
            self.p.y = y;
        }
        self.heading(block);
        self.p.y = self.p.y.max(controls_bottom);
        (self.x, self.width) = (x, width);
        let mut previous: Option<&Item> = None;
        for item in &block.content {
            self.p.y += match (previous, item) {
                (None, _) if !has_heading && block.controls.is_empty() => 0.,
                (Some(Item::Text(_)), Item::Text(_)) => 4.,
                (Some(Item::Chart(_)), Item::Text(_)) | (Some(Item::Text(_)), Item::Legend(_)) => {
                    5.
                }
                (_, Item::Chart(_)) if self.paired_chart => 9.,
                (None, Item::Chart(_)) if !block.card => 8.,
                (_, Item::Chart(_) | Item::Share(_)) => 14.,
                _ => 10.,
            };
            self.item(item);
            previous = Some(item);
        }
        if let Some(background) = background {
            self.p.y += inset;
            self.inset(-inset);
            background.setFrame(rect(self.x, top, self.width, self.p.y - top));
        }
        self.p.y += if narrow { 14. } else { 20. };
    }

    fn item(&mut self, item: &Item) {
        match item {
            Item::Text(text) => self.note(text),
            Item::Warning(text) => {
                self.symbol(
                    "exclamationmark.triangle.fill",
                    rect(self.x, self.p.y, 16., 16. * self.p.scale),
                    &NSColor::systemOrangeColor(),
                );
                self.x += 22.;
                self.width -= 22.;
                self.text(text, 12., 0., &NSColor::labelColor());
                self.x -= 22.;
                self.width += 22.;
            }
            Item::Identifier(text) => {
                let top = self.p.y;
                self.width -= 36.;
                let field = self.text(text, 12., 0., &NSColor::secondaryLabelColor());
                self.width += 36.;
                field.setTag(self.identifier_tag);
                field.setSelectable(true);
                field.setToolTip(Some(&NSString::from_str(localized(
                    self.p.ko,
                    "선택하여 복사",
                    "Select to copy",
                ))));
                self.p.y = self.p.y.max(top + 26.);
                let title = localized(self.p.ko, "세션 식별자 복사", "Copy session identifier");
                let action =
                    DesktopAction::Command(format!("copy-usage-id/{}", self.identifier_tag));
                self.identifier_tag -= 1;
                let copy = Button::new(
                    self.p.mtm,
                    "",
                    rect(self.x + self.width - 30., top, 30., 25.),
                    Click::Send(action.clone()),
                    false,
                );
                copy.icon("doc.on.doc", title);
                copy.setBordered(false);
                self.p.view.bind_choices(&copy, action, title, vec![]);
            }
            Item::Links(choices) => self.links(choices),
            Item::Toggle(choice) => self.toggle(choice),
            Item::Disclosure(choice) => self.disclosure(choice),
            Item::Chart(chart) => self.plot(chart),
            Item::Legend(items) => self.legend(items),
            Item::Share(items) => self.share(items),
            Item::Metric(metric) => self.metric(metric, 28.),
            Item::Today(metric, parts) => self.today(metric, parts),
            Item::History(items) => self.history(items),
            Item::Row(row) => self.row(row),
            Item::Ranking(rows) => self.ranking(rows),
            Item::Limit(limit) => self.limit(limit),
        }
    }
}

impl Document {
    /// Only the visible, non-private document owns a copyable identifier.
    /// The command carries a field tag instead of a raw ID or session title.
    pub(in crate::native::settings) fn copy_usage_id(&self, tag: &str) {
        use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
        let Ok(tag) = tag.parse::<isize>() else {
            return;
        };
        if tag > -3001 || self.window().is_none_or(|window| !window.isVisible()) {
            return;
        }
        let Some(field) = self
            .viewWithTag(tag)
            .and_then(|v| v.downcast::<NSTextField>().ok())
        else {
            return;
        };
        let text = field.stringValue();
        if text.length() == 0 {
            return;
        }
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        // SAFETY: The immutable AppKit string type denotes plain text.
        pasteboard.setString_forType(&text, unsafe { NSPasteboardTypeString });
    }
}
