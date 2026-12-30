//! Explicit desktop requests. Fields and QR payloads live only in the active
//! sheet. No modal event loop is nested inside a model borrow.
use std::time::Duration;

use block2::RcBlock;
use coderim_presentation::{DesktopAction, Effect, Reply, Request};
use objc2::MainThreadOnly;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_app_kit::{
    NSAccessibility, NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSBezierPath,
    NSColor, NSImage, NSImageView, NSPasteboard, NSPasteboardTypeString, NSSecureTextField,
    NSTextField, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString, NSURL, ns_string};
use qrcode::{Color, QrCode};

use super::{
    Shell, active, after, localized,
    services::{self, Service},
};

enum Content {
    Input(Retained<NSTextField>),
    Connection(Vec<Retained<NSTextField>>),
    Qr(String),
    Releases,
}

pub(super) struct Sheet {
    alert: Retained<NSAlert>,
    serial: u64,
    content: Content,
}

fn qr_image(payload: &str) -> Option<Retained<NSImage>> {
    if payload.is_empty() || payload.len() > 2048 {
        return None;
    }
    let code = QrCode::new(payload.as_bytes()).ok()?;
    let size = code.width();
    // Integer-sized modules with a four-module quiet zone at all four edges.
    let unit = (304. / (size + 8) as f64).floor().max(1.);
    let length = unit * (size + 8) as f64;
    let draw = RcBlock::new(move |rect: NSRect| {
        NSColor::whiteColor().setFill();
        NSBezierPath::bezierPathWithRect(rect).fill();
        let ink = NSBezierPath::bezierPath();
        for y in 0..size {
            for x in 0..size {
                if code[(x, y)] == Color::Dark {
                    let origin = NSPoint::new(
                        rect.origin.x + (4 + x) as f64 * unit,
                        rect.origin.y + (3 + size - y) as f64 * unit,
                    );
                    ink.appendBezierPathWithRect(NSRect::new(origin, NSSize::new(unit, unit)));
                }
            }
        }
        NSColor::blackColor().setFill();
        ink.fill();
        Bool::YES
    });
    Some(NSImage::imageWithSize_flipped_drawingHandler(
        NSSize::new(length, length),
        false,
        &draw,
    ))
}

impl Sheet {
    fn manual_release(mtm: MainThreadMarker, serial: u64, ko: bool) -> Self {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(localized(
            ko,
            "이 빌드에서 업데이트를 확인할 수 없습니다",
            "Update checks are unavailable in this build",
        )));
        alert.setInformativeText(&NSString::from_str(localized(
            ko,
            "서명된 시험판 피드를 사용할 수 없습니다. GitHub에서 공개 릴리스를 확인할 수 있습니다.",
            "No signed preview feed is available. You can view the published releases on GitHub.",
        )));
        alert.addButtonWithTitle(&NSString::from_str(localized(
            ko,
            "릴리스 보기",
            "View Releases",
        )));
        alert
            .addButtonWithTitle(&NSString::from_str(localized(ko, "취소", "Cancel")))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        Self {
            alert,
            serial,
            content: Content::Releases,
        }
    }

    fn input(
        mtm: MainThreadMarker,
        serial: u64,
        ko: bool,
        title: &str,
        detail: &str,
        secret: bool,
    ) -> Self {
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(320., 28.));
        let field: Retained<NSTextField> = if secret {
            NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), frame).into_super()
        } else {
            NSTextField::initWithFrame(NSTextField::alloc(mtm), frame)
        };
        field.setUsesSingleLineMode(true);
        field.setAllowsEditingTextAttributes(false);
        field.setEditable(true);
        field.setSelectable(true);
        field.setAccessibilityLabel(Some(&NSString::from_str(title)));
        alert.setAccessoryView(Some(&field));
        alert.addButtonWithTitle(&NSString::from_str(localized(ko, "확인", "Confirm")));
        alert
            .addButtonWithTitle(&NSString::from_str(localized(ko, "취소", "Cancel")))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        alert.window().setInitialFirstResponder(Some(&field));
        Self {
            alert,
            serial,
            content: Content::Input(field),
        }
    }

    fn connection(
        mtm: MainThreadMarker,
        serial: u64,
        ko: bool,
        title: &str,
        detail: &str,
        fields: &[(String, bool, bool)],
    ) -> Self {
        use objc2_app_kit::{NSFont, NSScrollView, NSView};
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(detail));
        let height = fields.len() as f64 * 59.;
        let visible = height.min(240.);
        let frame = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        let scroll =
            NSScrollView::initWithFrame(NSScrollView::alloc(mtm), frame(0., 0., 338., visible));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        let document = NSView::initWithFrame(
            NSView::alloc(mtm),
            frame(0., 0., scroll.contentSize().width, height),
        );
        let mut editors = Vec::new();
        for (i, (caption, secret, saved)) in fields.iter().enumerate() {
            let y = height - (i + 1) as f64 * 59.;
            let label = NSTextField::labelWithString(&NSString::from_str(caption), mtm);
            label.setFont(Some(&NSFont::systemFontOfSize_weight(12., 0.2)));
            label.setFrame(frame(3., y + 34., 306., 19.));
            label.setToolTip(Some(&NSString::from_str(caption)));
            document.addSubview(&label);
            let rect = frame(4., y + 6., 308., 26.);
            let editor: Retained<NSTextField> = if *secret {
                NSSecureTextField::initWithFrame(NSSecureTextField::alloc(mtm), rect).into_super()
            } else {
                NSTextField::initWithFrame(NSTextField::alloc(mtm), rect)
            };
            editor.setAccessibilityLabel(Some(&NSString::from_str(caption)));
            editor.setPlaceholderString(Some(&NSString::from_str(if *saved {
                localized(ko, "저장됨 · 변경하려면 입력", "Saved · enter to replace")
            } else {
                localized(ko, "미설정", "Not configured")
            })));
            editor.setUsesSingleLineMode(true);
            editor.setAllowsEditingTextAttributes(false);
            document.addSubview(&editor);
            editors.push(editor);
        }
        scroll.setDocumentView(Some(&document));
        scroll
            .contentView()
            .scrollToPoint(NSPoint::new(0., height - visible));
        alert.setAccessoryView(Some(&scroll));
        alert.addButtonWithTitle(&NSString::from_str(localized(ko, "저장", "Save")));
        alert
            .addButtonWithTitle(&NSString::from_str(localized(ko, "취소", "Cancel")))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        if let Some(first) = editors.first() {
            alert.window().setInitialFirstResponder(Some(first));
        }
        Self {
            alert,
            serial,
            content: Content::Connection(editors),
        }
    }

    fn qr(
        mtm: MainThreadMarker,
        serial: u64,
        ko: bool,
        title: &str,
        payload: String,
    ) -> Option<Self> {
        let image = qr_image(&payload)?;
        let view = NSImageView::imageViewWithImage(&image, mtm);
        view.setFrame(NSRect::new(NSPoint::ZERO, image.size()));
        view.setAllowsCutCopyPaste(false);
        view.setAccessibilityLabel(Some(&NSString::from_str(localized(
            ko,
            "일회용 연결 QR 코드",
            "One-time pairing QR code",
        ))));
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(localized(ko,
            "5분 안에 iPhone으로 스캔하거나 연결 코드를 복사하세요. 다른 사람과 공유하지 마세요.",
            "Scan with your iPhone within five minutes or copy the pairing code. Keep this code private.")));
        alert.setAccessoryView(Some(&view));
        alert.addButtonWithTitle(&NSString::from_str(localized(ko, "완료", "Done")));
        alert.addButtonWithTitle(&NSString::from_str(localized(ko, "코드 복사", "Copy code")));
        alert
            .addButtonWithTitle(&NSString::from_str(localized(
                ko,
                "연결 취소",
                "Cancel pairing",
            )))
            .setKeyEquivalent(ns_string!("\u{1b}"));
        Some(Self {
            alert,
            serial,
            content: Content::Qr(payload),
        })
    }

    fn result(&self, code: isize) -> Reply {
        match &self.content {
            Content::Input(field) => {
                let output = if code == NSAlertFirstButtonReturn {
                    let value = field.stringValue().to_string();
                    if value.is_empty() {
                        Reply::Cancel
                    } else if value.len() > 16 * 1024 {
                        Reply::Failed
                    } else {
                        Reply::Text(value)
                    }
                } else {
                    Reply::Cancel
                };
                let _ = field.abortEditing();
                field.setStringValue(ns_string!(""));
                output
            }
            Content::Connection(editors) => {
                let mut values = Vec::new();
                for field in editors {
                    if code == NSAlertFirstButtonReturn {
                        values.push(field.stringValue().to_string());
                    }
                    let _ = field.abortEditing();
                    field.setStringValue(ns_string!(""));
                }
                if values.iter().any(|v| v.len() > 16 * 1024) {
                    Reply::Failed
                } else if values.iter().all(|v| v.trim().is_empty()) {
                    Reply::Cancel
                } else {
                    Reply::Fields(values)
                }
            }
            Content::Qr(_) if code == NSAlertFirstButtonReturn => Reply::Success,
            Content::Qr(payload) if code == NSAlertSecondButtonReturn => {
                let pasteboard = NSPasteboard::generalPasteboard();
                pasteboard.clearContents();
                // SAFETY: An immutable AppKit constant used for its defined string type.
                let kind = unsafe { NSPasteboardTypeString };
                if pasteboard.setString_forType(&NSString::from_str(payload), kind) {
                    Reply::Success
                } else {
                    Reply::Failed
                }
            }
            _ => Reply::Cancel,
        }
    }
}

impl Shell {
    /// An alert's accessory view can be wrapped inside several private
    /// AppKit views. Stop animations on our own view directly.
    pub(super) fn stop_qr_motion(&self) {
        if let Some(sheet) = self.sheet.borrow().as_ref()
            && matches!(sheet.content, Content::Qr(_))
            && let Some(layer) = sheet.alert.accessoryView().and_then(|v| v.layer())
        {
            layer.removeAllAnimations();
        }
    }

    /// Resolve a current button by command instead of retaining the view
    /// from the previous settings document (which may now be private).
    pub(super) fn restore_pairing_focus(&self) -> bool {
        use super::button::Button;
        let Some(settings) = self.settings.get() else {
            return false;
        };
        let model = self.model.borrow();
        if self.closing.get()
            || model.section != coderim_presentation::Section::General
            || (!self.smoke && !settings.window.isVisible())
        {
            return false;
        }
        let Some(view) = settings.scroll.documentView() else {
            return false;
        };
        let buttons = view.subviews();
        for id in ["phone-qr", "phone-pair", "phone-preview", "phone-cancel"] {
            let command = DesktopAction::Command(id.into());
            if let Some(target) = buttons
                .iter()
                .filter_map(|v| v.downcast::<Button>().ok())
                .find(|b| b.isEnabled() && b.sends(&command))
                && settings.window.makeFirstResponder(Some(&target))
            {
                target.scrollRectToVisible(target.bounds());
                return true;
            }
        }
        false
    }

    fn choose_path(&self, serial: u64, title: &str, directory: bool, initial: Option<&str>) {
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.app.mtm());
        panel.setMessage(Some(&NSString::from_str(title)));
        panel.setCanChooseDirectories(directory);
        panel.setCanChooseFiles(!directory);
        panel.setCanCreateDirectories(false);
        panel.setShowsHiddenFiles(true);
        panel.setAllowsMultipleSelection(false);
        if let Some(path) = initial {
            let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
            panel.setDirectoryURL(Some(&url));
        }
        let host = if self.account_window.window.isVisible() && directory && initial.is_none() {
            &self.account_window.window
        } else {
            self.show_settings();
            &self.settings.window
        };
        self.panel.replace(Some((serial, panel.clone())));
        let id = self.id;
        let handler = RcBlock::new(move |response| {
            active(|shell| {
                if shell.id != id
                    || shell
                        .panel
                        .borrow()
                        .as_ref()
                        .is_none_or(|(s, _)| *s != serial)
                {
                    return;
                }
                let Some((_, panel)) = shell.panel.take() else {
                    return;
                };
                let value = if response == 1 {
                    panel
                        .URL()
                        .filter(|url| url.isFileURL())
                        .and_then(|url| url.path())
                        .map_or(Reply::Cancel, |p| Reply::Text(p.to_string()))
                } else {
                    Reply::Cancel
                };
                shell.dispatch(DesktopAction::Reply(serial, value));
            })
        });
        panel.beginSheetModalForWindow_completionHandler(host, &handler);
    }

    pub(super) fn expired_sheet(&self) -> bool {
        let active = self.model.borrow().request.as_ref().map(|req| req.serial);
        self.sheet
            .borrow()
            .as_ref()
            .is_some_and(|s| Some(s.serial) != active)
            || self
                .panel
                .borrow()
                .as_ref()
                .is_some_and(|(serial, _)| Some(*serial) != active)
    }
    pub(super) fn cancel_sheet(&self) {
        self.stop_qr_motion();
        let panel = self.panel.take();
        if let Some((serial, panel)) = panel {
            // SAFETY: this is our own currently presented open panel.
            unsafe {
                panel.cancel(None);
            }
            if !self.closing.get() {
                self.dispatch(DesktopAction::Reply(serial, Reply::Cancel));
            }
        }
        let old = self.sheet.take();
        if let Some(sheet) = old {
            let _ = sheet.result(0);
            if !self.smoke
                && let Some(parent) = sheet.alert.window().sheetParent()
            {
                parent.endSheet_returnCode(&sheet.alert.window(), 0);
            }
            if !self.closing.get() {
                self.dispatch(DesktopAction::Reply(sheet.serial, Reply::Cancel));
            }
        }
    }

    pub(super) fn finish_sheet(&self, serial: u64, value: isize) {
        if self
            .sheet
            .borrow()
            .as_ref()
            .is_none_or(|s| s.serial != serial)
        {
            return;
        }
        self.stop_qr_motion();
        let sheet = self.sheet.take();
        if let Some(sheet) = sheet {
            self.dispatch(DesktopAction::Reply(serial, sheet.result(value)));
            if matches!(sheet.content, Content::Releases) && value == NSAlertFirstButtonReturn {
                self.dispatch(DesktopAction::Command("releases".into()));
            }
        }
    }

    fn show_sheet(&self, sheet: Sheet) {
        let serial = sheet.serial;
        let expires = matches!(sheet.content, Content::Qr(_));
        if expires {
            self.pairing_sheet.set(Some(serial));
        }
        let id = self.id;
        let alert = sheet.alert.clone();
        if expires && let Some(view) = alert.accessoryView() {
            super::settings::pairing_entry(&view, self.model.borrow().reduce_motion);
        }
        self.sheet.replace(Some(sheet));
        if self.smoke {
            return;
        }
        let host = if self.model.borrow().accounts.is_some()
            && self.account_window.window.isVisible()
            && !expires
        {
            &self.account_window.window
        } else {
            self.show_settings();
            &self.settings.window
        };
        let handler = RcBlock::new(move |value| {
            active(|shell| {
                if shell.id == id {
                    shell.finish_sheet(serial, value);
                }
            })
        });
        alert.beginSheetModalForWindow_completionHandler(host, Some(&handler));
        if expires {
            after(id, Duration::from_secs(300), move |shell| {
                if shell
                    .sheet
                    .borrow()
                    .as_ref()
                    .is_some_and(|s| s.serial == serial)
                {
                    shell.cancel_sheet();
                }
            });
        }
    }

    pub(super) fn clear_login_copy(&self) {
        if let Some(change) = self.sign_in_copy.take() {
            let board = NSPasteboard::generalPasteboard();
            // Preserve anything the user copied since the sign-in link.
            if board.changeCount() == change {
                board.clearContents();
            }
        }
    }

    pub(super) fn request(&self, request: Request, ko: bool) {
        let serial = request.serial;
        if self
            .last_effect
            .get()
            .is_some_and(|previous| previous >= serial)
        {
            return;
        }
        self.last_effect.set(Some(serial));
        self.cancel_sheet();
        let mtm = self.app.mtm();
        let response = match request.effect {
            Effect::ShowSettings => {
                self.show_settings();
                Reply::Success
            }
            Effect::PreviewChime(name) => {
                if self.smoke {
                    Reply::Cancel
                } else if self
                    .notifications
                    .as_ref()
                    .is_some_and(|hub| hub.play(&name))
                {
                    Reply::Success
                } else {
                    Reply::Failed
                }
            }
            Effect::FocusOwner(owner) => {
                if self.smoke {
                    // Exercise the normal failed-request fallback without
                    // inspecting or activating any installed application.
                    Reply::Failed
                } else {
                    let revision = self.model.borrow().task_revision;
                    match super::focus::activate(&self.app, owner) {
                        Ok(target) => {
                            after(self.id, Duration::from_millis(450), move |shell| {
                                let model = shell.model.borrow();
                                if model.task_revision != revision
                                    || model.request.as_ref().is_none_or(|r| r.serial != serial)
                                {
                                    return;
                                }
                                drop(model);
                                let result = super::focus::result(target);
                                shell.dispatch(DesktopAction::Reply(serial, Reply::Focus(result)));
                            });
                            return;
                        }
                        Err(error) => Reply::Focus(error),
                    }
                }
            }
            Effect::ChoosePath {
                title,
                directory,
                initial,
            } => {
                if self.smoke {
                    Reply::Cancel
                } else {
                    return self.choose_path(serial, &title, directory, initial.as_deref());
                }
            }
            Effect::Input {
                title,
                detail,
                secret,
            } => {
                return self.show_sheet(Sheet::input(mtm, serial, ko, &title, &detail, secret));
            }
            Effect::Connection {
                title,
                detail,
                fields,
            } => {
                if fields.is_empty() {
                    Reply::Cancel
                } else {
                    return self
                        .show_sheet(Sheet::connection(mtm, serial, ko, &title, &detail, &fields));
                }
            }
            Effect::ShowQr { title, payload } => {
                if let Some(sheet) = Sheet::qr(mtm, serial, ko, &title, payload) {
                    return self.show_sheet(sheet);
                }
                Reply::Failed
            }
            Effect::CodexSignIn { link, copy } => {
                if self.smoke {
                    Reply::Cancel
                } else if copy {
                    let board = NSPasteboard::generalPasteboard();
                    board.clearContents();
                    // SAFETY: The AppKit constant identifies the system string type.
                    let kind = unsafe { NSPasteboardTypeString };
                    if board.setString_forType(&NSString::from_str(link.url()), kind) {
                        self.sign_in_copy.set(Some(board.changeCount()));
                        Reply::Success
                    } else {
                        Reply::Failed
                    }
                } else if let Some(url) = NSURL::URLWithString(&NSString::from_str(link.url()))
                    && NSWorkspace::sharedWorkspace().openURL(&url)
                {
                    Reply::Success
                } else {
                    Reply::Failed
                }
            }
            Effect::Open(destination) => {
                let safe = crate::links::permitted(&destination);
                if safe
                    && !self.smoke
                    && let Some(url) = NSURL::URLWithString(&NSString::from_str(&destination))
                    && NSWorkspace::sharedWorkspace().openURL(&url)
                {
                    Reply::Success
                } else {
                    Reply::Failed
                }
            }
            Effect::LoginItem(enabled) if !self.smoke => services::invoke(
                mtm,
                if enabled {
                    Service::EnableLogin
                } else {
                    Service::DisableLogin
                },
            ),
            Effect::CheckUpdates if self.menu.automatic.get().is_none() => {
                return self.show_sheet(Sheet::manual_release(mtm, serial, ko));
            }
            Effect::CheckUpdates if !self.smoke => services::invoke(mtm, Service::CheckUpdates),
            Effect::LoginItem(_) | Effect::CheckUpdates => Reply::Failed,
        };
        self.dispatch(DesktopAction::Reply(serial, response));
    }

    pub(super) fn verify_transient_panels(
        &self,
        actions: &std::sync::mpsc::Receiver<DesktopAction>,
    ) -> Result<(), String> {
        let expect = |id, reply| {
            if actions.try_recv() == Ok(DesktopAction::Reply(id, reply)) {
                Ok(())
            } else {
                Err("Incorrect sheet response".to_string())
            }
        };
        let mut model = coderim_presentation::DesktopState {
            section: coderim_presentation::Section::General,
            rows: vec![coderim_presentation::Row {
                title: "Pair iPhone".into(),
                detail: String::new(),
                action: Some(DesktopAction::Command("phone-pair".into())),
            }],
            request: Some(Request {
                serial: 5,
                effect: Effect::ShowQr {
                    title: "Pair".into(),
                    payload: "test-expired-pairing".into(),
                },
            }),
            ..Default::default()
        };
        self.apply(model.clone());
        self.apply(model.clone());
        if self.sheet.borrow().is_none() || actions.try_recv().is_ok() {
            return Err("Pairing sheet was lost during a normal refresh".into());
        }
        let accessory = self
            .sheet
            .borrow()
            .as_ref()
            .and_then(|s| s.alert.accessoryView())
            .ok_or("Missing QR image")?;
        model.reduce_motion = true;
        self.apply(model.clone());
        if accessory
            .layer()
            .and_then(|layer| layer.animationKeys())
            .is_some_and(|keys| keys.count() != 0)
        {
            return Err("QR kept animating after Reduce Motion".into());
        }
        self.settings.window.makeFirstResponder(None);
        model.request = None;
        self.apply(model.clone());
        self.finish_sheet(5, NSAlertFirstButtonReturn);
        expect(5, Reply::Cancel)?;
        if self.sheet.borrow().is_some() || actions.try_recv().is_ok() {
            return Err("Expired QR sheet was still actionable".into());
        }
        if self.pairing_sheet.get().is_some()
            || self
                .settings
                .window
                .firstResponder()
                .and_then(|r| r.downcast::<super::button::Button>().ok())
                .is_none_or(|b| !b.sends(&DesktopAction::Command("phone-pair".into())))
        {
            return Err("Pairing did not return to its current button".into());
        }
        for serial in [6, 7] {
            model.request = Some(Request {
                serial,
                effect: Effect::Connection {
                    title: "Quota".into(),
                    detail: "Fixture".into(),
                    fields: vec![
                        ("Region".into(), false, false),
                        ("API key".into(), true, true),
                    ],
                },
            });
            self.apply(model.clone());
            let fields = match self.sheet.borrow().as_ref().map(|s| &s.content) {
                Some(Content::Connection(fields)) if fields.len() == 2 => fields.clone(),
                _ => return Err("No connection editor".into()),
            };
            if fields[0].clone().downcast::<NSSecureTextField>().is_ok()
                || fields[1].clone().downcast::<NSSecureTextField>().is_err()
                || fields.iter().any(|f| f.stringValue().length() != 0)
            {
                return Err("Invalid connection field or saved value exposed".into());
            }
            fields[0].setStringValue(ns_string!("test-region"));
            if serial == 6 {
                fields[1].setStringValue(ns_string!("synthetic"));
                self.cancel_sheet();
                expect(serial, Reply::Cancel)?;
            } else {
                self.finish_sheet(serial, NSAlertFirstButtonReturn);
                expect(
                    serial,
                    Reply::Fields(vec!["test-region".into(), String::new()]),
                )?;
            }
            if fields.iter().any(|f| f.stringValue().length() != 0) {
                return Err("Editor retained a submitted value".into());
            }
        }
        println!(
            "PASS expired QR dismissal, masked connection form, cleared inputs and retained blank values"
        );
        Ok(())
    }

    pub(super) fn test_input(&self, value: &str, accepted: bool) -> bool {
        if !self.smoke {
            return false;
        }
        let saved = self.sheet.borrow();
        let Some(Sheet {
            serial,
            content: Content::Input(field),
            ..
        }) = saved.as_ref()
        else {
            return false;
        };
        let secure = field.clone().downcast::<NSSecureTextField>().is_ok();
        let serial = *serial;
        field.setStringValue(&NSString::from_str(value));
        drop(saved);
        self.finish_sheet(
            serial,
            if accepted {
                NSAlertFirstButtonReturn
            } else {
                0
            },
        );
        secure
    }
}
