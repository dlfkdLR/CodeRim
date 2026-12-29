//! Browsing and filtering never request work. Adding or retrying is explicit.
mod catalog;
mod list;
mod row;
use super::super::{Shell, active};
use super::*;
use coderim_contracts::Descriptor;
use coderim_presentation::provider::{Choice, Match, Status};
use objc2_app_kit::NSImage;
use std::{cell::RefCell, collections::BTreeSet};

struct Entry<'a> {
    id: &'a str,
    title: &'a str,
    detail: &'a str,
}

fn search_rank(d: &Descriptor, query: &str) -> Option<Match> {
    coderim_presentation::provider::search_rank(
        query,
        &d.id,
        d.display_name(),
        [&d.guide, &d.guide_ko],
    )
}

fn no_results(ko: bool) -> &'static str {
    localized(
        ko,
        "일치하는 제공업체가 없습니다. 다른 이름이나 ID로 검색해 보세요.",
        "No matching providers. Try a different name or ID.",
    )
}

fn logo(view: &NSView, id: &str, x: f64, y: f64) {
    let mtm = view.mtm();
    let box_view = NSView::initWithFrame(NSView::alloc(mtm), rect(x, y, 28., 28.));
    color(
        &box_view,
        &NSColor::labelColor().colorWithAlphaComponent(0.075),
        7.,
    );
    let logo = super::super::brand::logo(mtm, id, 19).or_else(|| {
        NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("square.grid.2x2"),
            None,
        )
    });
    if let Some(image) = logo {
        let badge = NSImageView::imageViewWithImage(&image, mtm);
        badge.setFrame(rect(4., 4., 20., 20.));
        badge.setContentTintColor(Some(&NSColor::labelColor()));
        badge.setAccessibilityElement(false);
        box_view.addSubview(&badge);
    }
    view.addSubview(&box_view);
}

pub(in super::super) struct Picker {
    pub(in super::super) panel: Retained<NSWindow>,
    pub(in super::super) search: Retained<NSSearchField>,
    pub(in super::super) scroll: Retained<NSScrollView>,
    initial: Vec<String>,
    choices: RefCell<Vec<Choice>>,
    pending: RefCell<BTreeSet<String>>,
    summary: Retained<NSTextField>,
    last_query: RefCell<String>,
    ko: bool,
    scale: f64,
}

/// Sheet state lives only until the detail back action or a change of context.
pub(super) struct SheetOrigin {
    query: String,
    top: f64,
    initial: Vec<String>,
    provider: String,
}

impl Picker {
    fn new(shell: &Shell, initial: Vec<String>, choices: Vec<Choice>, ko: bool) -> Self {
        let mtm = shell.app.mtm();
        let host = &shell.settings.window;
        let size = host.contentView().expect("settings content").bounds().size;
        let width = (size.width - 24.).clamp(350., 600.);
        let height = (size.height - 18.).clamp(296., 520.);
        let scale = system_scale();
        let large = scale > 1.1;
        // SAFETY: the window is retained by Picker through endSheet.
        let panel = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0., 0., width, height),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            panel.setReleasedWhenClosed(false);
        }
        let title = localized(ko, "제공업체 추가", "Add Provider");
        panel.setTitle(&NSString::from_str(title));
        let root = backdrop(mtm, rect(0., 0., width, height));
        panel.setContentView(Some(&root));
        let heading = label(
            mtm,
            title,
            &NSFont::systemFontOfSize_weight(17. * scale, 0.3),
            &NSColor::labelColor(),
        );
        heading.sizeToFit();
        let heading_size = heading.frame().size;
        heading.setFrameOrigin(NSPoint::new(20., height - 29. - heading_size.height / 2.));
        root.addSubview(&heading);
        let summary = label(
            mtm,
            "",
            &NSFont::monospacedDigitSystemFontOfSize_weight(12. * scale, 0.),
            &NSColor::secondaryLabelColor(),
        );
        let summary_x = heading_size.width + 32.;
        summary.setFrame(rect(
            summary_x,
            height - 29. - 9. * scale,
            width - summary_x - 108.,
            18. * scale,
        ));
        summary.setAlignment(NSTextAlignment::Right);
        root.addSubview(&summary);
        let close = Button::new(
            mtm,
            localized(ko, "완료", "Done"),
            rect(
                width - 96.,
                height - if large { 48. } else { 44. },
                78.,
                if large { 38. } else { 30. },
            ),
            Click::Send(DesktopAction::Command("close-picker".into())),
            false,
        );
        if large {
            close.setControlSize(NSControlSize::Large);
        }
        close.setKeyEquivalent(ns_string!("\u{1b}"));
        root.addSubview(&close);
        let search_y = height - if large { 91. } else { 82. };
        let search = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            rect(19., search_y, width - 38., if large { 36. } else { 29. }),
        );
        if large {
            search.setControlSize(NSControlSize::Large);
        }
        let placeholder = NSString::from_str(localized(
            ko,
            "제공업체 이름 또는 ID 검색",
            "Search by provider name or ID",
        ));
        search.setPlaceholderString(Some(&placeholder));
        search.setAccessibilityLabel(Some(&placeholder));
        search.setSendsSearchStringImmediately(true);
        search.setSendsWholeSearchString(false);
        search.setMaximumRecents(0);
        search.setRecentsAutosaveName(None);
        // SAFETY: same owner and signature as the settings search field.
        unsafe {
            search.setTarget(Some(&shell.delegate));
            search.setAction(Some(sel!(codeRimPickerSearch:)));
        }
        root.addSubview(&search);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(0., 8., width, search_y - 12.),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(false);
        scroll.setDrawsBackground(false);
        scroll.setAutohidesScrollers(scroll.scrollerStyle() != NSScrollerStyle::Legacy);
        root.addSubview(&scroll);
        Self {
            panel,
            search,
            scroll,
            initial,
            choices: RefCell::new(choices),
            pending: RefCell::default(),
            summary,
            last_query: RefCell::default(),
            ko,
            scale,
        }
    }

    pub(in super::super) fn render(&self) {
        // Search changes restart at the first match. A redraw for an
        // appearance change preserves the active row and scroll position.
        if *self.last_query.borrow() == self.search.stringValue().to_string() {
            self.update();
        } else {
            self.redraw(0., None);
        }
    }

    fn update(&self) {
        let focus = self
            .panel
            .firstResponder()
            .and_then(|v| v.downcast::<Button>().ok())
            .and_then(|b| b.navigation_action());
        self.redraw(self.scroll.documentVisibleRect().origin.y, focus);
    }

    fn redraw(&self, top: f64, focus: Option<DesktopAction>) {
        use objc2_app_kit::NSAppearanceCustomization;
        self.panel
            .effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
                self.render_in_appearance(top)
            }));
        self.panel.recalculateKeyViewLoop();
        if let Some(action) = focus {
            self.focus(&action);
        }
    }

    fn focus(&self, action: &DesktopAction) {
        if let Some(doc) = self.scroll.documentView() {
            let find = |command: &DesktopAction| {
                doc.subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<Button>().ok())
                    .find(|v| v.isEnabled() && v.sends(command))
            };
            let target = find(action).or_else(|| {
                let DesktopAction::Command(command) = &action else {
                    return None;
                };
                let id = command.split('/').nth(1)?;
                find(&DesktopAction::SelectProvider(id.into()))
            });
            if let Some(button) = target {
                self.panel.makeFirstResponder(Some(&button));
            }
        }
    }
}

impl Shell {
    pub(in super::super) fn open_picker(&self) {
        if self.settings.window.attachedSheet().is_some() || self.picker.borrow().is_some() {
            return;
        }
        let model = self.model.borrow();
        let Some(ids) = model.added_providers.as_ref() else {
            return;
        };
        if self.settings.editing_providers.replace(false) {
            self.settings.render(&model, false);
        }
        let origin = self.settings.picker_origin.take();
        let initial = origin
            .as_ref()
            .map_or_else(|| ids.clone(), |s| s.initial.clone());
        let picker = Picker::new(self, initial, model.provider_choices.clone(), model.ko);
        // Carry a useful list filter into Add. Empty searches and searches
        // matching only existing connections open the full catalog. Back
        // always restores the sheet's own query, including a cleared field.
        if let Some(query) = origin.as_ref().map(|state| &state.query).or_else(|| {
            (!model.search.trim().is_empty()
                && model.rows.iter().any(|row| {
                    matches!(&row.action, Some(DesktopAction::SelectProvider(id)) if !ids.contains(id))
                }))
                .then_some(&model.search)
        }) {
            picker.search.setStringValue(&NSString::from_str(query));
        }
        if self.smoke {
            picker.panel.setAlphaValue(0.);
            picker.panel.setIgnoresMouseEvents(true);
        }
        // AppKit can run its sheet slide synchronously. Lay out the rows
        // before the first animated frame, then restore focus on attachment.
        picker.redraw(origin.as_ref().map_or(0., |s| s.top), None);
        self.settings
            .window
            .beginSheet_completionHandler(&picker.panel, None);
        picker.panel.makeFirstResponder(Some(&picker.search));
        if let Some(state) = origin {
            picker.focus(&DesktopAction::SelectProvider(state.provider));
        }
        self.picker.replace(Some(picker));
    }

    pub(in super::super) fn adding_provider(&self, id: &str) -> bool {
        let current = self.picker.borrow();
        let Some(picker) = current.as_ref() else {
            return false;
        };
        if !picker
            .choices
            .borrow()
            .iter()
            .any(|c| c.id == id && matches!(c.status, Status::Ready | Status::SaveFailed))
            || !picker.pending.borrow_mut().insert(id.into())
        {
            return false;
        }
        picker.update();
        true
    }

    pub(in super::super) fn picker_leaving(&self) -> bool {
        self.picker.borrow().is_some() && self.settings.picker_origin.borrow().is_some()
    }

    pub(in super::super) fn leave_picker(&self, id: &str) -> bool {
        if let Some(picker) = self.picker.borrow().as_ref() {
            // Keep the existing content in place until the engine has
            // supplied the destination. Only accept the first activation.
            if self.picker_leaving() {
                return false;
            }
            self.settings.picker_origin.replace(Some(SheetOrigin {
                query: picker.search.stringValue().to_string(),
                top: picker.scroll.documentVisibleRect().origin.y,
                initial: picker.initial.clone(),
                provider: id.to_owned(),
            }));
        }
        true
    }

    fn submit_provider_page(&self) {
        // Submit the new parent content before beginSheet/endSheet starts
        // its own animation. Otherwise the entire transition shows stale UI.
        self.settings.window.displayIfNeeded();
        objc2_quartz_core::CATransaction::flush();
    }

    pub(in super::super) fn sync_picker(&self, previous: &DesktopState, next: &DesktopState) {
        if next.added_providers.as_ref().is_none_or(Vec::is_empty) {
            self.settings.editing_providers.set(false);
        }
        if next.section != Section::Providers {
            self.settings.picker_origin.take();

            self.close_picker();
            return;
        }
        if next.added_providers.is_some()
            && previous.selected_provider.is_some()
            && self.settings.picker_origin.borrow().is_some()
        {
            self.submit_provider_page();
            self.open_picker();
        } else if next.added_providers.is_none() {
            if self.picker.borrow().is_some() && next.selected_provider.is_some() {
                self.submit_provider_page();
            }
            self.close_picker();
        } else if let Some(picker) = self.picker.borrow().as_ref()
            && (*picker.choices.borrow() != next.provider_choices
                || !picker.pending.borrow().is_empty())
        {
            picker.pending.borrow_mut().retain(|id| {
                next.provider_choices
                    .iter()
                    .any(|c| c.id == *id && c.status == Status::Ready)
            });
            picker.choices.replace(next.provider_choices.clone());
            picker.update();
        }
    }

    pub(in super::super) fn close_picker(&self) {
        if let Some(picker) = self.picker.take() {
            picker.panel.makeFirstResponder(None);
            self.settings.window.endSheet(&picker.panel);
            picker.panel.orderOut(None);
            picker.panel.close();
            if let Some(doc) = self.settings.scroll.documentView()
                && let Some(add) = doc
                    .subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<Button>().ok())
                    .find(|button| button.sends(&DesktopAction::Command("provider-picker".into())))
            {
                self.settings.window.makeFirstResponder(Some(&add));
            }
        }
    }
}

impl Button {
    // A search-field Return belongs to the input method. A focused button
    // is the only sheet control allowed to activate a row with Return.
    pub(in super::super) fn picker_return(&self, repeat: bool) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        if !self.isEnabled()
            || window
                .firstResponder()
                .and_then(|r| r.downcast::<Button>().ok())
                .is_none_or(|b| !std::ptr::eq(&*b, self))
        {
            return false;
        }
        let mut allowed = false;
        active(|shell| {
            allowed = shell
                .picker
                .borrow()
                .as_ref()
                .is_some_and(|p| p.panel == window && !composing(&p.search));
        });
        if allowed && !repeat {
            self.accessibilityPerformPress();
        }
        allowed
    }
}
