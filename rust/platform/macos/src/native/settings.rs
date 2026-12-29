mod accounts;
mod detail;
pub(super) use accounts::Accounts;
mod motion;
mod navigation;
mod usage;
pub(super) use motion::{animate_layer, needs_update, pairing_entry};
mod form;
mod general;
mod keyboard;
mod notch_preferences;
mod providers;
pub(super) use providers::Picker;
mod sidebar;
pub(super) use sidebar::{constrain, toolbar_ids, toolbar_item};
use std::cell::Cell;

use coderim_presentation::{Chart, DesktopAction, DesktopState, Edge, Row, Section, Size, count};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBackingStoreType, NSBezierPath, NSButtonType,
    NSCellImagePosition, NSColor, NSControlSize, NSFont, NSFontTextStyleBody, NSImageView,
    NSScrollView, NSScrollerStyle, NSSearchField, NSTextAlignment, NSTextField, NSView, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSDictionary, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use objc2_quartz_core::CALayer;

use super::{
    Delegate,
    button::{Button, Click},
    localized,
};
use crate::layout::{Bounds, percent_text, reading, reading_note, ring_text};

fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    Bounds::new(x, y, width.max(1.), height.max(1.)).into()
}

fn color(view: &NSView, background: &NSColor, radius: f64) {
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        let layer: &CALayer = &layer;
        layer.setCornerRadius(radius);
        layer.setBackgroundColor(Some(&background.CGColor()));
    }
}

fn label(
    mtm: MainThreadMarker,
    text: &str,
    font: &NSFont,
    color: &NSColor,
) -> Retained<NSTextField> {
    let text = NSString::from_str(text);
    let label = NSTextField::labelWithString(&text, mtm);
    label.setFont(Some(font));
    label.setTextColor(Some(color));
    label.setAccessibilityLabel(Some(&text));
    label
}

pub(super) fn system_scale() -> f64 {
    // SAFETY: AppKit's Body constant and an empty options dictionary are
    // valid on all supported macOS versions. No global preferences are set.
    let body = unsafe {
        NSFont::preferredFontForTextStyle_options(NSFontTextStyleBody, &NSDictionary::new())
    };
    (body.pointSize() / NSFont::systemFontSize()).clamp(1., 1.5)
}

fn fit_label(label: &NSTextField, width: f64, minimum: f64) -> f64 {
    label.setPreferredMaxLayoutWidth(width);
    label
        .sizeThatFits(NSSize::new(width, 10_000.))
        .height
        .ceil()
        .max(minimum)
}

pub(super) fn searchable(model: &DesktopState) -> bool {
    model.can_search()
}

pub(super) fn composing(search: &NSSearchField) -> bool {
    search.currentEditor().is_some_and(|editor| {
        // SAFETY: AppKit's field editor is an NSTextInputClient. This is
        // the read-only, zero-argument BOOL selector for marked IME input.
        unsafe { msg_send![&*editor, hasMarkedText] }
    })
}

fn symbol(section: Section) -> &'static str {
    match section {
        Section::General => "gearshape",
        Section::Usage => "chart.bar.xaxis",
        Section::Providers => "person.crop.circle.fill",
        Section::Notch => "inset.filled.topthird.rectangle",
        Section::Diagnostics => "slider.horizontal.3",
        Section::Information => "info.circle",
    }
}

define_class!(
    // SAFETY: drawRect: has the exact NSView signature. Resolve semantic
    // colors in the window's drawing context so captures and appearance
    // changes retain the same contrast as a visible settings window.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustSettingsBackdrop"]
    struct Backdrop;

    impl Backdrop {
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance(&self) {
            // SAFETY: NSView's zero-argument notification has void return.
            unsafe { let _: () = msg_send![super(self), viewDidChangeEffectiveAppearance]; }
            let Some(window) = self.window() else { return; };
            // Finish AppKit's appearance walk before replacing subviews.
            // Resolve the latest model inside the callback.
            super::active(|s| {
                if s.smoke { return; }
                if s.settings.get().is_some_and(|settings| window == settings.window) {
                    super::enqueue(s.id, |shell| shell.settings.render(&shell.model.borrow(), false));
                } else if window == s.account_window.window {
                    super::enqueue(s.id, |shell| shell.account_window.render(&shell.model.borrow(), false));
                } else {
                    super::enqueue(s.id, |shell| {
                        if let Some(picker) = shell.picker.borrow().as_ref() { picker.render(); }
                    });
                }
            });
        }

        #[unsafe(method(drawRect:))]
        fn draw(&self, dirty: NSRect) {
            NSColor::windowBackgroundColor().setFill();
            NSBezierPath::bezierPathWithRect(dirty).fill();
        }

        #[unsafe(method(isOpaque))]
        fn opaque(&self) -> bool { true }
    }
);

define_class!(
    // SAFETY: This NSView subclass changes only the direction in which its
    // document grows. The scroll view uses the same top origin as the page.
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustDocument"]
    #[ivars = form::Bindings]
    struct Document;

    impl Document {
        #[unsafe(method(codeRimSetting:))]
        fn change(&self, sender:&objc2_app_kit::NSControl) {
            self.change_setting(sender);
        }
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool { true }
    }
);

fn backdrop(mtm: MainThreadMarker, frame: NSRect) -> Retained<Backdrop> {
    // SAFETY: NSView's designated initializer accepts an NSRect.
    unsafe { msg_send![Backdrop::alloc(mtm), initWithFrame: frame] }
}

struct Page {
    view: Retained<Document>,
    mtm: MainThreadMarker,
    y: f64,
    width: f64,
    ko: bool,
    scale: f64,
}

impl Page {
    const PAD: f64 = 20.;

    fn new(mtm: MainThreadMarker, size: NSSize, ko: bool, scale: f64) -> Self {
        let frame = NSRect::new(NSPoint::ZERO, size);
        // SAFETY: NSView's designated initializer accepts a single NSRect.
        let allocated = Document::alloc(mtm).set_ivars(form::Bindings::default());
        let view = unsafe { msg_send![super(allocated), initWithFrame: frame] };
        Self {
            view,
            mtm,
            width: size.width - Self::PAD * 2.,
            y: 8.,
            ko,
            scale,
        }
    }

    fn wrapped(
        &self,
        text: &str,
        size: f64,
        weight: f64,
        color: &NSColor,
        area: NSRect,
    ) -> Retained<NSTextField> {
        let title = NSString::from_str(text);
        let label = NSTextField::wrappingLabelWithString(&title, self.mtm);
        label.setFont(Some(&NSFont::systemFontOfSize_weight(
            size * self.scale,
            weight,
        )));
        label.setTextColor(Some(color));
        label.setMaximumNumberOfLines(0);
        let height = fit_label(&label, area.size.width, area.size.height);
        label.setFrame(rect(area.origin.x, area.origin.y, area.size.width, height));
        label.setAccessibilityLabel(Some(&title));
        self.view.addSubview(&label);
        label
    }

    fn size_button(&self, button: &Button) {
        if self.scale > 1.1 {
            button.setControlSize(NSControlSize::Large);
            button.setFont(Some(&NSFont::systemFontOfSize((13. * self.scale).min(17.))));
        }
    }

    fn brand(&self, provider: &str, y: f64, points: u8) -> f64 {
        let Some(image) = super::brand::logo(self.mtm, provider, points) else {
            return 0.;
        };
        let edge = f64::from(points);
        let badge = NSImageView::imageViewWithImage(&image, self.mtm);
        badge.setContentTintColor(Some(&NSColor::labelColor()));
        badge.setFrame(rect(Self::PAD, y, edge, edge));
        badge.setAccessibilityElement(false);
        self.view.addSubview(&badge);
        edge + 12.
    }

    fn separator(&mut self) {
        let line = NSView::initWithFrame(
            NSView::alloc(self.mtm),
            rect(Self::PAD, self.y, self.width, 1.),
        );
        color(&line, &NSColor::separatorColor(), 0.);
        self.view.addSubview(&line);
        self.y += 1.;
    }

    fn chart(&mut self, chart: &Chart) {
        let (Some(first), Some(last)) = (chart.bars.first(), chart.bars.last()) else {
            return;
        };
        self.y += 10.;
        let maximum = chart
            .bars
            .iter()
            .map(|bar| bar.value)
            .max()
            .unwrap_or_default();
        let peak = localized(self.ko, "최대", "Peak");
        let summary = label(
            self.mtm,
            &format!("{peak} {}", count(maximum, true)),
            &NSFont::systemFontOfSize(12. * self.scale),
            &NSColor::secondaryLabelColor(),
        );
        summary.setAlignment(NSTextAlignment::Right);
        summary.sizeToFit();
        let width = summary.frame().size.width.ceil() + 3.;
        let height = self
            .wrapped(
                &chart.title,
                13.,
                0.23,
                &NSColor::labelColor(),
                rect(
                    Self::PAD,
                    self.y,
                    self.width - width - 12.,
                    21. * self.scale,
                ),
            )
            .frame()
            .size
            .height;
        summary.setFrame(rect(Self::PAD + self.width - width, self.y, width, height));
        summary.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{peak} {}",
            count(maximum, false)
        ))));
        self.view.addSubview(&summary);
        self.y += height + 1.;
        let plot =
            super::chart::Plot::new(self.mtm, chart, rect(Self::PAD, self.y, self.width, 92.));
        self.view.addSubview(&plot);
        self.y += 95.;
        for (right, mark) in [(false, first), (true, last)] {
            if right && chart.bars.len() == 1 {
                continue;
            }
            let axis = label(
                self.mtm,
                &mark.label,
                &NSFont::systemFontOfSize(11. * self.scale),
                &NSColor::secondaryLabelColor(),
            );
            if right {
                axis.setAlignment(NSTextAlignment::Right);
            }
            let half = self.width * 0.5;
            axis.setFrame(rect(
                Self::PAD + if right { half } else { 0. },
                self.y,
                half,
                17. * self.scale,
            ));
            self.view.addSubview(&axis);
        }
        self.y += 17. * self.scale + 8.;
        self.separator();
    }

    fn preview(&mut self, model: &DesktopState) {
        let heading = label(
            self.mtm,
            model.sample_title(),
            &NSFont::systemFontOfSize_weight(12. * self.scale, 0.22),
            &NSColor::secondaryLabelColor(),
        );
        heading.setFrame(rect(Self::PAD, self.y, self.width, 19. * self.scale));
        self.view.addSubview(&heading);
        self.y += 19. * self.scale + 4.;
        let height = 66. * self.scale;
        let width = self.width.min(290. * self.scale);
        let frame = rect(Self::PAD, self.y, width, height);
        let preview = super::notch::Preview::new(self.mtm, frame, model);
        self.view.addSubview(&preview);
        self.y += height + 10.;
    }

    fn toggle(&mut self, title: &str, on: bool, action: DesktopAction) {
        let toggle = Button::new(
            self.mtm,
            title,
            rect(Self::PAD, self.y, self.width, 31. * self.scale),
            Click::Send(action),
            false,
        );
        toggle.setButtonType(NSButtonType::Switch);
        self.size_button(&toggle);
        toggle.setState(isize::from(on));
        self.view.addSubview(&toggle);
        self.y += 31. * self.scale + 3.;
    }

    fn group(&mut self, title: &str, choices: &[(&str, DesktopAction, bool)]) {
        self.y += 12.;
        let heading = label(
            self.mtm,
            title,
            &NSFont::systemFontOfSize_weight(12. * self.scale, 0.22),
            &NSColor::secondaryLabelColor(),
        );
        heading.setFrame(rect(Self::PAD, self.y, self.width, 18. * self.scale));
        self.view.addSubview(&heading);
        self.y += 18. * self.scale + 3.;
        // Measure each title with the checkmark so changing the selection
        // never moves the controls or changes the keyboard order.
        let mut buttons = Vec::with_capacity(choices.len());
        let mut widest: f64 = 0.;
        for (choice, action, selected) in choices {
            let button = Button::new(
                self.mtm,
                &format!("✓ {choice}"),
                NSRect::ZERO,
                Click::Send(action.clone()),
                false,
            );
            button.setButtonType(NSButtonType::PushOnPushOff);
            button.setState(isize::from(*selected));
            self.size_button(&button);
            button.sizeToFit();
            widest = widest.max(button.frame().size.width);
            if !selected {
                button.setTitle(&NSString::from_str(choice));
            }
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!("{title} · {choice}"))));
            buttons.push(button);
        }
        let columns = if (widest + 3.) * buttons.len() as f64 <= self.width {
            buttons.len().max(1)
        } else {
            2
        };
        for line in buttons.chunks(columns) {
            let cell = self.width / line.len() as f64;
            for (index, button) in line.iter().enumerate() {
                button.setFrame(rect(
                    Self::PAD + index as f64 * cell,
                    self.y,
                    cell - 3.,
                    29. * self.scale,
                ));
                self.view.addSubview(button);
            }
            self.y += 29. * self.scale + 5.;
        }
    }

    fn controls(&mut self, model: &DesktopState) {
        if model.reviewing {
            return;
        }
        let ko = model.ko;
        let has = |action: &DesktopAction| {
            model
                .rows
                .iter()
                .any(|row| row.action.as_ref() == Some(action))
        };
        match model.section {
            Section::Notch => {
                if !has(&DesktopAction::ToggleVisible) {
                    self.toggle(
                        localized(ko, "노치 표시", "Show notch"),
                        model.visible,
                        DesktopAction::ToggleVisible,
                    );
                }
                if !has(&DesktopAction::ToggleHover) {
                    self.toggle(
                        localized(ko, "포인터를 올리면 펼치기", "Expand on hover"),
                        model.hover,
                        DesktopAction::ToggleHover,
                    );
                }
                if !has(&DesktopAction::ToggleAlerts) {
                    self.toggle(
                        localized(ko, "한도 알림", "Limit notifications"),
                        model.alerts,
                        DesktopAction::ToggleAlerts,
                    );
                }
                // A simple state can omit the form. In that case keep the native
                // placement controls next to the fallback switches above.
                if !model.rows.iter().any(notch_preferences::placement_row) {
                    self.notch_position(model);
                }
            }
            Section::Usage => {
                if model.usage.is_some() {
                    self.usage_page(model);
                    return;
                }
                // Surface short, accessible readings without guessing whether
                // a missing percentage means no quota, a count or an error.
                let readings = if model.search.is_empty() {
                    &model.rings[..]
                } else {
                    &[]
                };
                for ring in readings.iter().take(3) {
                    let percent = percent_text(ring, model.remaining);
                    let text = ring_text(ring, model.remaining, model.ko);
                    let leading = self.brand(&ring.id, self.y + 9., 25);
                    let trailing = if reading(ring, model.remaining).is_some() {
                        let side =
                            NSFont::monospacedDigitSystemFontOfSize_weight(23. * self.scale, 0.23);
                        let amount = label(self.mtm, &percent, &side, &NSColor::labelColor());
                        let metric = if model.remaining {
                            localized(ko, "남음", "Remaining")
                        } else {
                            localized(ko, "사용", "Used")
                        };
                        let unit = label(
                            self.mtm,
                            metric,
                            &NSFont::systemFontOfSize(11. * self.scale),
                            &NSColor::secondaryLabelColor(),
                        );
                        let width = 85. * self.scale;
                        for (field, offset, height) in [(&amount, -2., 30.), (&unit, 26., 18.)] {
                            field.setAlignment(NSTextAlignment::Right);
                            field.setFrame(rect(
                                Self::PAD + self.width - width,
                                self.y + offset * self.scale,
                                width,
                                height * self.scale,
                            ));
                            field.setAccessibilityElement(false);
                            self.view.addSubview(field);
                        }
                        width + 7.
                    } else {
                        0.
                    };
                    let width = self.width - leading - trailing;
                    let x = Self::PAD + leading;
                    let caption = self.wrapped(
                        &ring.label,
                        15.,
                        0.23,
                        &NSColor::labelColor(),
                        rect(x, self.y, width, 22. * self.scale),
                    );
                    let detail = reading_note(ring, model.remaining, ko);
                    let note = self.wrapped(
                        &detail,
                        12.,
                        0.,
                        &NSColor::secondaryLabelColor(),
                        rect(
                            x,
                            self.y + caption.frame().size.height + 2.,
                            width,
                            20. * self.scale,
                        ),
                    );
                    // A single action and VoiceOver stop spans the wrapped label,
                    // the note and the right-aligned percentage.
                    caption.setAccessibilityElement(false);
                    note.setAccessibilityElement(false);
                    let height = (note.frame().origin.y + note.frame().size.height - self.y)
                        .max(44. * self.scale);
                    let button = Button::new(
                        self.mtm,
                        "",
                        rect(Self::PAD, self.y, self.width, height),
                        Click::Send(DesktopAction::SelectProvider(ring.id.clone())),
                        false,
                    );
                    button.overlay();
                    button.setAccessibilityLabel(Some(&NSString::from_str(&text)));
                    button.setToolTip(Some(&NSString::from_str(&text)));
                    self.view.addSubview(&button);
                    self.y += height + 9.;
                }
                if !readings.is_empty() {
                    self.separator();
                }
                self.usage_overview(model);
            }
            _ => {}
        }
    }

    fn row(&mut self, row: &Row) {
        let title = match &row.action {
            Some(DesktopAction::Command(key)) if key == "set/codex_path" => {
                localized(self.ko, "파일 선택…", "Choose File…")
            }
            _ => row.button_title(self.ko),
        };
        let chevron = match &row.action {
            Some(DesktopAction::Command(key))
                if key.starts_with("expand/") || key.starts_with("records-expand/") =>
            {
                Some("chevron.right")
            }
            Some(DesktopAction::Command(key))
                if key.starts_with("collapse/") || key.starts_with("records-collapse/") =>
            {
                Some("chevron.down")
            }
            _ => None,
        };
        let action_button = row.action.as_ref().map(|action| {
            let button = Button::new(
                self.mtm,
                title,
                NSRect::ZERO,
                Click::Send(action.clone()),
                false,
            );
            self.size_button(&button);
            if chevron.is_none() {
                button.sizeToFit();
            }
            button
        });
        let target_width = action_button
            .as_ref()
            .map(|b| {
                if chevron.is_some() {
                    38.
                } else {
                    (b.frame().size.width + 10.).ceil().max(84.)
                }
            })
            .unwrap_or(0.);
        let leading = match &row.action {
            Some(DesktopAction::OpenAccounts(id))
                if coderim_contracts::provider(id)
                    .is_some_and(|p| p.display_name() == row.title) =>
            {
                self.brand(id, self.y + 12., 20)
            }
            // The local setup header already identifies the tool. Both
            // connection choices should start on the same leading edge.
            Some(DesktopAction::Connect(id)) if matches!(id.as_str(), "codex" | "claude") => 0.,
            Some(DesktopAction::SelectProvider(id) | DesktopAction::Connect(id)) => {
                self.brand(id, self.y + 12., 20)
            }
            _ => 0.,
        };
        let available = (self.width - leading - target_width - 8.).max(40.);
        let top = self.y;
        self.y += 11.;
        for (text, size, weight, color) in [
            (&row.title, 13., 0.22, NSColor::labelColor()),
            (&row.detail, 12., 0., NSColor::secondaryLabelColor()),
        ] {
            if text.is_empty() {
                continue;
            }
            let label = self.wrapped(
                text,
                size,
                weight,
                &color,
                rect(
                    Self::PAD + leading,
                    self.y,
                    available,
                    size * self.scale + 5.,
                ),
            );
            if chevron.is_some() {
                label.setAccessibilityElement(false);
            }
            self.y += label.frame().size.height + 2.;
        }
        let height = 29. * self.scale;
        self.y = (self.y + 9.).max(top + height + 16.);
        if let Some(button) = action_button {
            let mid = (self.y + top) / 2.;
            if let Some(symbol) = chevron {
                if let Some(image) =
                    objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(
                        &NSString::from_str(symbol),
                        None,
                    )
                {
                    let view = NSImageView::imageViewWithImage(&image, self.mtm);
                    view.setFrame(rect(Self::PAD + self.width - 27., mid - 9., 18., 18.));
                    view.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                    view.setAccessibilityElement(false);
                    self.view.addSubview(&view);
                }
                button.setFrame(rect(Self::PAD, top, self.width, self.y - top));
                button.overlay();
                button.track_fill();
                button.disclosure(symbol == "chevron.down");
                button.setToolTip(Some(&NSString::from_str(title)));
            } else {
                button.setFrame(rect(
                    Self::PAD + self.width - target_width,
                    mid - height / 2.,
                    target_width,
                    height,
                ));
            }
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                "{} · {}",
                row.title, title
            ))));
            button.setAccessibilityHelp(Some(&NSString::from_str(&row.detail)));
            self.view.addSubview(&button);
        }
        self.separator();
    }

    fn finish(self, scroll: &NSScrollView, top: f64) {
        let visible = scroll.contentSize();
        let height = (self.y + Self::PAD).max(visible.height);
        self.view.setFrameSize(NSSize::new(visible.width, height));
        scroll.setDocumentView(Some(&self.view));
        let clip = scroll.contentView();
        clip.scrollToPoint(NSPoint::new(
            0.,
            top.min((height - visible.height).max(0.)).max(0.),
        ));
        scroll.reflectScrolledClipView(&clip);
    }
}

pub(super) struct Settings {
    pub window: Retained<NSWindow>,
    pub search: Retained<NSSearchField>,
    pub scroll: Retained<NSScrollView>,
    pub sidebar: Retained<NSView>,
    tools: Retained<sidebar::Tools>,
    accessory: Retained<objc2_app_kit::NSTitlebarAccessoryViewController>,
    scope: Retained<objc2_app_kit::NSPopUpButton>,
    sidebar_width: Cell<f64>,
    resize_handle: Retained<NSView>,
    subtitle: std::cell::RefCell<String>,
    status: Retained<NSTextField>,

    refresh: Retained<Button>,
    rendering: Cell<bool>,
    navigation: navigation::Navigation,
    picker_origin: std::cell::RefCell<Option<providers::SheetOrigin>>,
    editing_providers: Cell<bool>,
    sidebar_hidden: Cell<bool>,
    sidebar_narrow: Cell<bool>,
    search_context: Cell<Option<(Section, bool, u64)>>,
    empty_submitted: Cell<bool>,
    tab_on_results: Cell<bool>,
}

fn replacement(root: &NSView, old: &Button) -> Option<Retained<Button>> {
    root.subviews()
        .iter()
        .filter_map(|child| match child.downcast::<Button>() {
            Ok(button) => button.same_control(old).then_some(button),
            Err(view) => view
                .downcast::<super::chart::Plot>()
                .ok()
                .and_then(|plot| replacement(&plot, old)),
        })
        .min_by(|a, b| {
            // A provider can occur both in the summary and in the rows below.
            let distance = |b: &Button| (b.frame().origin.y - old.frame().origin.y).abs();
            distance(a).total_cmp(&distance(b))
        })
        .or_else(|| {
            let DesktopAction::Command(command) = old.navigation_action()? else {
                return None;
            };
            let (id, _) = command.strip_prefix("reorder/")?.split_once('/')?;
            let target = DesktopAction::SelectProvider(id.into());
            root.subviews()
                .iter()
                .filter_map(|v| v.downcast::<Button>().ok())
                .find(|b| b.sends(&target))
        })
}

/// Build the native window only when an explicit action needs it. A
/// notification or background observation must never create a settings view.
pub(super) struct DeferredSettings {
    loaded: std::cell::OnceCell<Settings>,
    delegate: Retained<Delegate>,
    smoke: bool,
}

impl DeferredSettings {
    pub(super) fn new(delegate: &Retained<Delegate>, smoke: bool) -> Self {
        Self {
            loaded: std::cell::OnceCell::new(),
            delegate: delegate.clone(),
            smoke,
        }
    }
    pub(super) fn get(&self) -> Option<&Settings> {
        self.loaded.get()
    }
}

impl std::ops::Deref for DeferredSettings {
    type Target = Settings;
    fn deref(&self) -> &Settings {
        self.loaded
            .get_or_init(|| Settings::new(self.delegate.mtm(), &self.delegate, self.smoke))
    }
}

impl Settings {
    fn new(mtm: MainThreadMarker, delegate: &Delegate, smoke: bool) -> Self {
        // SAFETY: AppKit will not auto-release the window on close. This
        // struct keeps the sole owning reference for the entire menu lifetime.
        let window = unsafe {
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable;
            let frame = rect(0., 0., 980., 680.);
            let window: Retained<keyboard::SettingsWindow> = msg_send![keyboard::SettingsWindow::alloc(mtm),
                initWithContentRect:frame, styleMask:style, backing:NSBackingStoreType::Buffered, defer:false
            ];
            window.setReleasedWhenClosed(false);
            window.into_super()
        };
        window.setTitle(ns_string!("CodeRim"));
        window.setContentMinSize(NSSize::new(464., 380.));
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        sidebar::configure(&window, delegate, smoke);
        let frame = window.contentLayoutRect();
        // SAFETY: initWithFrame: is NSView's designated constructor.
        let root: Retained<Backdrop> =
            unsafe { msg_send![Backdrop::alloc(mtm), initWithFrame: frame] };
        window.setContentView(Some(&root));
        let sidebar = sidebar::material(mtm);
        root.addSubview(&sidebar);
        let search = NSSearchField::new(mtm);
        search.setSendsSearchStringImmediately(true);
        search.setSendsWholeSearchString(false);
        search.setMaximumRecents(0);
        search.setRecentsAutosaveName(None);
        // SAFETY: Delegate owns the matching selector with an NSSearchField
        // parameter and lives until after this window is closed.
        unsafe {
            search.setDelegate(Some(ProtocolObject::from_ref(delegate)));
            search.setTarget(Some(delegate));
            search.setAction(Some(sel!(codeRimSearch:)));
        }
        let tools = sidebar::Tools::new(mtm);
        let scope = objc2_app_kit::NSPopUpButton::initWithFrame_pullsDown(
            objc2_app_kit::NSPopUpButton::alloc(mtm),
            NSRect::ZERO,
            false,
        );
        // SAFETY: The live delegate accepts this exact popup sender.
        unsafe {
            scope.setTarget(Some(delegate));
            scope.setAction(Some(sel!(codeRimScope:)));
        }
        tools.addSubview(&scope);
        tools.addSubview(&search);
        let scroll = NSScrollView::new(mtm);
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(false);
        scroll.setHasHorizontalScroller(false);
        scroll.setLineScroll(32.);
        root.addSubview(&scroll);
        let status = NSTextField::wrappingLabelWithString(ns_string!(""), mtm);
        status.setMaximumNumberOfLines(3);
        status.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let resize_handle = sidebar::handle(mtm);
        let refresh = Button::new(
            mtm,
            "",
            NSRect::ZERO,
            Click::Send(DesktopAction::Refresh),
            false,
        );
        refresh.setBordered(false);
        root.addSubview(&resize_handle);
        root.addSubview(&status);
        tools.addSubview(&refresh);
        // A titlebar accessory stays attached when AppKit moves low-priority
        // toolbar items into overflow, including while the field is editing.
        let accessory = objc2_app_kit::NSTitlebarAccessoryViewController::new(mtm);
        accessory.setLayoutAttribute(objc2_app_kit::NSLayoutAttribute::Right);
        accessory.setView(&tools);
        window.addTitlebarAccessoryViewController(&accessory);
        Self {
            window,
            search,
            scroll,
            sidebar,
            tools,
            accessory,
            scope,
            sidebar_width: Cell::new(sidebar::saved_width(smoke)),
            resize_handle,
            subtitle: std::cell::RefCell::default(),
            status,
            refresh,
            rendering: Cell::new(false),
            navigation: navigation::Navigation::default(),
            picker_origin: std::cell::RefCell::default(),
            editing_providers: Cell::new(false),
            sidebar_hidden: Cell::new(false),
            sidebar_narrow: Cell::new(false),
            search_context: Cell::new(None),
            empty_submitted: Cell::new(false),
            tab_on_results: Cell::new(false),
        }
    }

    pub fn find(&self) {
        self.tab_on_results.set(false);
        if self.search.isHidden()
            || composing(&self.search)
            || self.window.attachedSheet().is_some()
        {
            return;
        }
        self.capture_search_focus();
        if self.window.makeFirstResponder(Some(&self.search)) {
            // SAFETY: This is the window's own enabled, editable field.
            unsafe {
                self.search.selectText(None);
            }
        }
    }

    pub fn editing_allowed(&self) -> bool {
        !self.rendering.get() && !self.search.isHidden() && !composing(&self.search)
    }

    pub fn submitted_search(&self) -> Option<String> {
        self.tab_on_results.set(false);
        if !self.editing_allowed() {
            return None;
        }
        let query = self.search.stringValue().to_string();
        // Escape can trigger both the search-cell cancellation and the field
        // editor's commit. The second empty query would reset restored pages.
        let empty = query.is_empty();
        (!(self.empty_submitted.replace(empty) && empty)).then_some(query)
    }

    pub fn end_search(&self) {
        self.tab_on_results.set(false);
        if self.search.currentEditor().is_some() {
            let previous = self.rendering.replace(true);
            self.window.makeFirstResponder(None);
            self.rendering.set(previous);
        }
    }

    /// Keep keyboard focus on the control while revealing the resulting
    /// plot, even when a series was selected from the bottom of the page.
    pub fn reveal_selection(&self, before: &DesktopState, after: &DesktopState) {
        if after.usage.is_some() {
            self.usage_transition(before, after);
            return;
        }
        fn choice(model: &DesktopState) -> (Option<&str>, Option<&str>) {
            let mut picked = (None, None);
            for row in &model.rows {
                if row.detail.starts_with('✓')
                    && let Some(DesktopAction::Command(key)) = &row.action
                    && let Some(id) = key.strip_prefix("conversation/")
                {
                    if id.starts_with("series/") {
                        picked.1 = Some(id);
                    } else {
                        picked.0 = Some(id);
                    }
                }
            }
            picked
        }
        if after.section != Section::Usage
            || before.section != Section::Usage
            || before.chart.is_none()
            || after.chart.is_none()
            || choice(before) == choice(after)
        {
            return;
        }
        if let Some(page) = self.scroll.documentView()
            && let Some(plot) = page
                .subviews()
                .iter()
                .find_map(|v| v.downcast::<super::chart::Plot>().ok())
        {
            let frame = plot.frame();
            let pad = (self.scroll.contentSize().height - frame.size.height).clamp(0., 100.);
            page.scrollRectToVisible(rect(
                frame.origin.x,
                frame.origin.y - pad * 0.75,
                frame.size.width,
                frame.size.height + pad,
            ));
        }
    }

    fn status_line(&self, text: &str, scale: f64, nav: f64) {
        let note = NSString::from_str(text);
        self.status.setStringValue(&note);
        self.status
            .setFont(Some(&NSFont::systemFontOfSize(11. * scale)));
        self.status.setAccessibilityLabel(Some(&note));
        self.status.setToolTip(Some(&note));
        let compact = nav < 200.;
        let height = fit_label(&self.status, (nav - 28.).max(100.), 17. * scale)
            .min(51. * scale)
            .min((self.sidebar.frame().size.height - 6. * 36. * scale - 32.).max(0.));
        self.status.setHidden(compact || height < 17. * scale);
        self.status
            .setFrame(rect(14., 14., (nav - 28.).max(0.), height));
        let subtitle = self.subtitle.borrow();
        let shown =
            if self.status.isHidden() && !text.starts_with("CodeRim Preview") && !text.is_empty() {
                text
            } else {
                &subtitle
            };
        self.window.setSubtitle(&NSString::from_str(shown));
    }

    pub(in super::super) fn patch_status(&self, text: &str) -> bool {
        if self.rendering.get() {
            return false;
        }
        self.status_line(text, system_scale(), self.scroll.frame().origin.x);
        true
    }

    pub fn render(&self, model: &DesktopState, reset: bool) {
        self.render_scaled(model, reset, system_scale());
    }

    pub(super) fn render_scaled(&self, model: &DesktopState, reset: bool, scale: f64) {
        use objc2_app_kit::NSAppearanceCustomization;
        // CALayer stores resolved colors. Use the target window even when an
        // engine update arrives outside the window's drawing callback.
        self.window
            .effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
                self.render_in_appearance(model, reset, scale)
            }));
    }

    fn render_in_appearance(&self, model: &DesktopState, reset: bool, scale: f64) {
        let Some(content) = self.window.contentView() else {
            return;
        };
        if self.rendering.replace(true) {
            return;
        }
        let mtm = self.window.mtm();
        let size = content.bounds().size;
        let (width, height) = (size.width, size.height);
        let ko = model.ko;
        let edit_action = if reset {
            None
        } else {
            self.window
                .firstResponder()
                .and_then(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
                .and_then(|control| {
                    let document = self.scroll.documentView()?.downcast::<Document>().ok()?;
                    if !control.isDescendantOf(&document) || control.visibleRect().size.height <= 0.
                    {
                        return None;
                    }
                    document.action(&control)
                })
        };
        let focused = self
            .window
            .firstResponder()
            .and_then(|responder| responder.downcast::<Button>().ok())
            .filter(|button| {
                button.isDescendantOf(&self.sidebar) || button.isDescendantOf(&self.scroll)
            })
            .map(|button| {
                let side = button.isDescendantOf(&self.sidebar);
                let visible = button.visibleRect().size.height > 0.;
                (button, side, visible)
            });
        let moved_during_load = self.moved_during_load();
        let nav = self.layout_sidebar(model, size, scale);
        self.layout_tools(model, width, scale);
        let subtitle = if model.section == Section::Providers
            && let Some(id) = &model.selected_provider
        {
            let account = model
                .rows
                .iter()
                .find(|r| r.action == Some(DesktopAction::OpenAccounts(id.clone())))
                .map(|r| r.detail.as_str());
            let plan = model
                .rings
                .iter()
                .find(|s| &s.id == id)
                .and_then(|s| s.card.plan.as_deref());
            account
                .into_iter()
                .chain(plan)
                .collect::<Vec<_>>()
                .join(" · ")
        } else {
            String::new()
        };
        self.subtitle.replace(subtitle);
        self.status_line(&model.status, scale, nav);
        let top = if reset {
            0.
        } else {
            self.scroll.documentVisibleRect().origin.y
        };
        // A non-overlay scroller takes space when a short page is replaced
        // by a long one. Reserve that space before measuring line breaks.
        self.scroll
            .setAutohidesScrollers(self.scroll.scrollerStyle() != NSScrollerStyle::Legacy);
        self.scroll.setFrame(rect(nav, 0., width - nav, height));
        let mut page = Page::new(mtm, self.scroll.contentSize(), ko, scale);
        page.controls(model);
        if let Some(added) = &model.added_providers {
            page.provider_list(model, added, self.editing_providers.get());
        }
        let detail = page.provider_header(model);
        let mut panel = None;
        for (index, row) in model.rows.iter().enumerate() {
            if model.section == Section::Notch
                && !model.reviewing
                && notch_preferences::placement_row(row)
            {
                page.notch_position(model);
            }
            if detail
                && (index < 2
                    || matches!(&row.action,Some(DesktopAction::Command(k)) if matches!(k.as_str(),"retry"|"halt")))
            {
                continue;
            }
            if model.section == Section::Information
                && index == 0
                && row.action.is_none()
                && !model.reviewing
                && model.form.groups.contains_key(&0)
            {
                page.about(row);
                continue;
            }
            if model.added_providers.is_some()
                && matches!(row.action, Some(DesktopAction::SelectProvider(_)))
            {
                continue;
            }
            if usage::displayed_above(model, row) {
                continue;
            }
            if let Some(heading) = model.form.groups.get(&index) {
                if let Some(group) = panel.take() {
                    page.end_panel(group);
                }
                page.group_title(heading);
                if detail || matches!(model.section, Section::General | Section::Diagnostics) {
                    panel = Some((page.panel(), page.y));
                }
            }
            if !page.setting(model, index, row) {
                page.row(row);
            }
        }
        if let Some(group) = panel {
            page.end_panel(group);
        }
        let position = self.position(model, reset, top, &page.view, moved_during_load);
        page.finish(&self.scroll, position.top);
        self.window.recalculateKeyViewLoop();
        if let Some(action) = edit_action
            && let Some(doc) = self
                .scroll
                .documentView()
                .and_then(|v| v.downcast::<Document>().ok())
            && let Some(control) = doc
                .subviews()
                .iter()
                .filter_map(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
                .find(|v| {
                    doc.action(v).as_ref() == Some(&action) && v.visibleRect().size.height > 0.
                })
        {
            self.window.makeFirstResponder(Some(&control));
        } else if let Some(button) = position.focus {
            self.window.makeFirstResponder(Some(&button));
        } else if let Some((old, sidebar, visible)) = focused {
            let target = if sidebar {
                replacement(&self.sidebar, &old)
            } else if !reset {
                self.scroll
                    .documentView()
                    .and_then(|page| replacement(&page, &old))
            } else {
                None
            };
            if let Some(target) = target
                && self.window.makeFirstResponder(Some(&target))
                && visible
                && !reset
                && target.visibleRect().size.height > 0.
            {
                target.scrollRectToVisible(target.bounds());
            }
        }
        self.rendering.set(false);
        if self.tab_on_results.get() && self.search.currentEditor().is_some() {
            self.general_tab(false, &model.search);
        }
        self.remember_loading_position();
    }

    pub fn present(&self, app: &NSApplication, smoke: bool) {
        if smoke {
            // Exercise the real close/reopen lifecycle without activating the
            // test application or showing an interactive window on the desktop.
            self.window.setAlphaValue(0.);
            self.window.setIgnoresMouseEvents(true);
            self.window.orderFront(None);
        } else {
            app.activate();
            self.window.makeKeyAndOrderFront(None);
        }
        super::active(|shell| self.motion_changed(&shell.model.borrow(), false));
    }

    pub fn close(&self) {
        if let Some(toolbar) = self.window.toolbar() {
            toolbar.setDelegate(None);
        }
        self.window.setDelegate(None);
        self.window.orderOut(None);
        self.window.close();
    }
}
