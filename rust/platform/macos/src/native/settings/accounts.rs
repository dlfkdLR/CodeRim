//! The account window does not own the settings navigation stack. Its body
//! may outlive a verification request, so never retain previous labels on close.
use super::super::Shell;
use super::*;
use objc2_foundation::NSNotification;

pub(in super::super) struct Accounts {
    pub(in super::super) window: Retained<NSWindow>,
    pub(in super::super) scroll: Retained<NSScrollView>,
    dismissed: Cell<bool>,
}
fn command(row: &Row) -> &str {
    match &row.action {
        Some(DesktopAction::Command(c)) => c,
        _ => "",
    }
}
impl Accounts {
    pub(in super::super) fn new(mtm: MainThreadMarker, delegate: &Delegate) -> Self {
        let frame = rect(0., 0., 560., 400.);
        // SAFETY: AppKit must not release a window retained here on closing.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled
                    | NSWindowStyleMask::Closable
                    | NSWindowStyleMask::Resizable,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        };
        window.setContentMinSize(NSSize::new(500., 300.));
        window.setContentView(Some(&backdrop(mtm, frame)));
        window.center();
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        let scroll = NSScrollView::new(mtm);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(false);
        scroll.setAutohidesScrollers(scroll.scrollerStyle() != NSScrollerStyle::Legacy);
        Self {
            window,
            scroll,
            dismissed: Cell::new(false),
        }
    }
    pub(in super::super) fn owns(&self, note: &NSNotification) -> bool {
        note.object()
            .and_then(|v| v.downcast::<NSWindow>().ok())
            .as_ref()
            == Some(&self.window)
    }
    pub(in super::super) fn present(&self, app: &NSApplication, smoke: bool) {
        if self.dismissed.get() {
            return;
        }
        constrain(&self.window);
        if smoke {
            self.window.setAlphaValue(0.);
            self.window.setIgnoresMouseEvents(true);
            self.window.orderFront(None);
        } else {
            app.activate();
            self.window.makeKeyAndOrderFront(None);
        }
    }
    fn erase(&self) {
        self.window.makeFirstResponder(None);
        self.scroll.setDocumentView(None);
        if let Some(root) = self.window.contentView() {
            for v in root.subviews().iter() {
                v.removeFromSuperview();
            }
        }
        self.window.orderOut(None);
    }
    pub(in super::super) fn close(&self) {
        self.window.setDelegate(None);
        self.erase();
        self.window.close();
    }
    pub(in super::super) fn render(&self, model: &DesktopState, reset: bool) {
        use objc2_app_kit::NSAppearanceCustomization;
        self.window
            .effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
                self.render_in_appearance(model, reset)
            }));
    }

    fn render_in_appearance(&self, model: &DesktopState, reset: bool) {
        let Some(account) = model.accounts.as_ref() else {
            self.dismissed.set(false);
            self.erase();
            return;
        };
        if self.dismissed.get() {
            return;
        }
        let mtm = self.window.mtm();
        let root = self.window.contentView().expect("account window content");
        let previous = self.scroll.contentView().bounds().origin.y;
        let focused = self
            .window
            .firstResponder()
            .and_then(|v| v.downcast::<Button>().ok());
        self.window.setAutorecalculatesKeyViewLoop(false);
        for v in root.subviews().iter() {
            v.removeFromSuperview();
        }
        let ko = model.ko;
        let NSSize {
            width: w,
            height: h,
        } = root.bounds().size;
        let scale = system_scale();
        let vendor = if account.provider == "codex" {
            "Codex"
        } else {
            "Claude Code"
        };
        let caption = format!("{vendor} {}", localized(ko, "계정", "Accounts"));
        self.window.setTitle(&NSString::from_str(&caption));
        let title = label(
            mtm,
            &caption,
            &NSFont::systemFontOfSize_weight(18. * scale, 0.3),
            &NSColor::labelColor(),
        );
        let header = 28. * scale;
        title.setFrame(rect(22., h - header - 12., w - 42., header));
        root.addSubview(&title);
        let hint = if account.busy {
            localized(ko, "계정 확인 중…", "Checking account…")
        } else if account.reviewing {
            localized(
                ko,
                "계정과 적용 범위를 확인하세요.",
                "Review the account and scope.",
            )
        } else if account.provider == "codex" {
            localized(
                ko,
                "한도만 보면 현재 감시 프로필은 그대로 유지됩니다.",
                "Viewing limits keeps the monitored profile unchanged.",
            )
        } else {
            localized(
                ko,
                "Claude Desktop 로그인은 별도로 관리됩니다.",
                "Claude Desktop uses a separate sign-in.",
            )
        };
        let sub = label(
            mtm,
            hint,
            &NSFont::systemFontOfSize(12. * scale.min(1.25)),
            &NSColor::secondaryLabelColor(),
        );
        sub.setFrame(rect(22., h - header - 38., w - 44., 24.));
        root.addSubview(&sub);
        let status = if model.status.starts_with("CodeRim Preview") {
            localized(
                ko,
                "프로필 참조는 이 Mac의 키체인에 보관합니다.",
                "Profile references stay in this Mac’s Keychain.",
            )
        } else {
            &model.status
        };
        let footer = NSTextField::wrappingLabelWithString(&NSString::from_str(status), mtm);
        footer.setFont(Some(&NSFont::systemFontOfSize(11. * scale)));
        footer.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let fh = fit_label(&footer, w - 44., 18.).min(h * 0.26);
        footer.setFrame(rect(22., 12., w - 44., fh));
        footer.setAccessibilityLabel(Some(&NSString::from_str(status)));
        root.addSubview(&footer);
        let mut left = 20.;
        let mut footer_keys = Vec::new();
        let can_sign_in = account.rows.iter().any(|r| command(r) == "account-new");
        let mut actions = account.rows.iter().collect::<Vec<_>>();
        actions.sort_by_key(|r| match command(r) {
            "account-save" => 0,
            "account-new" => 1,
            _ => 2,
        });
        for row in actions {
            let id = command(row);
            let button_title = match id {
                "account-save" => localized(ko, "기본 계정 저장", "Save Default"),
                "account-new" => localized(ko, "＋ 계정 추가…", "＋ Add Account…"),
                "account-add" if can_sign_in => {
                    localized(ko, "로그인된 프로필 열기…", "Open signed-in folder…")
                }
                "account-add" => localized(ko, "＋ 프로필 추가…", "＋ Add Profile…"),
                "account-cancel" if account.busy => localized(ko, "취소", "Cancel"),
                "account-cancel" => &row.title,
                _ => continue,
            };
            footer_keys.push(id);
            let button = Button::new(
                mtm,
                button_title,
                NSRect::ZERO,
                Click::Send(DesktopAction::Command(id.into())),
                false,
            );
            let width = if id == "account-add" && can_sign_in {
                button.icon("folder", button_title);
                36.
            } else {
                button.sizeToFit();
                (button.frame().size.width + 8.).min(w - 130. - left)
            };
            button.setFrame(rect(left, fh + 20., width, 30.));
            button.setAccessibilityHelp(Some(&NSString::from_str(&row.detail)));
            root.addSubview(&button);
            left += width + 8.;
        }
        let done = Button::new(
            mtm,
            localized(ko, "완료", "Done"),
            rect(w - 101., fh + 20., 82., 30.),
            Click::Send(DesktopAction::Command("account-close".into())),
            false,
        );
        done.setKeyEquivalent(ns_string!("\u{1b}"));
        root.addSubview(&done);
        let bottom = fh + 63.;
        let line = NSView::initWithFrame(NSView::alloc(mtm), rect(22., bottom - 2., w - 44., 1.));
        color(&line, &NSColor::separatorColor(), 0.);
        root.addSubview(&line);
        self.scroll
            .setFrame(rect(0., bottom, w, h - bottom - header - 44.));
        root.addSubview(&self.scroll);
        let mut page = Page::new(mtm, self.scroll.contentSize(), ko, scale);
        let mut rows = account
            .rows
            .iter()
            .filter(|row| !footer_keys.contains(&command(row)))
            .peekable();
        while let Some(row) = rows.next() {
            if command(row).starts_with("previous/") {
                page.row(row);
            } else if let Some((_, key)) = command(row).split_once('/') {
                let mut group = vec![row];
                while let Some(next) = rows.next_if(|n| {
                    command(n)
                        .split_once('/')
                        .is_some_and(|(_, other)| other == key)
                }) {
                    group.push(next);
                }
                page.account_group(&row.detail, &group);
            } else {
                page.row(row);
            }
        }
        let controls: Vec<_> = page
            .view
            .subviews()
            .iter()
            .chain(root.subviews().iter())
            .filter_map(|v| v.downcast::<Button>().ok())
            .filter(|b| b.isEnabled() && !b.isHidden())
            .collect();
        page.finish(&self.scroll, if reset { 0. } else { previous });
        // The scroll view and footer have different parents. Define the
        // document-first Tab order explicitly, including the final Done key.
        for (current, next) in controls.iter().zip(controls.iter().cycle().skip(1)) {
            // SAFETY: Both are retained descendants of this window throughout
            // the synchronous setup. AppKit links views without owning them.
            unsafe {
                current.setNextKeyView(Some(next));
            }
        }
        if let Some(first) = controls.first() {
            self.window.setInitialFirstResponder(Some(first));
            if !reset
                && let Some(old) = focused
                && let Some(button) = controls.iter().find(|b| b.same_control(&old))
            {
                self.window.makeFirstResponder(Some(button));
            }
        }
        if reset
            && !model.reduce_motion
            && !objc2_app_kit::NSWorkspace::sharedWorkspace()
                .accessibilityDisplayShouldReduceMotion()
        {
            motion::animate(&self.scroll, ns_string!("opacity"), 0.45, 1., 0.16);
        }
    }
}

impl Page {
    fn account_group(&mut self, label: &str, group: &[&Row]) {
        let top = self.y + 8.;
        let field = self.wrapped(
            label,
            13.,
            0.22,
            &NSColor::labelColor(),
            rect(Self::PAD, top, self.width, 18. * self.scale),
        );
        self.y = top + field.frame().size.height + 5.;
        let mut x = Self::PAD;
        let height = 29. * self.scale.min(1.25);
        for row in group {
            let Some(action) = row.action.clone() else {
                continue;
            };
            let title = match command(row).split('/').next() {
                Some("account-launch") => localized(self.ko, "새 CLI 열기…", "Open new CLI…"),
                Some("account-view") => localized(self.ko, "한도만 보기", "View limits"),
                Some("account-login") => localized(self.ko, "기본 로그인…", "Default login…"),
                Some("account-switch") => localized(self.ko, "감시 프로필 변경…", "Monitor…"),
                Some("account-remove") => localized(self.ko, "제거…", "Forget…"),
                _ => &row.title,
            };
            let button = Button::new(self.mtm, title, NSRect::ZERO, Click::Send(action), false);
            self.size_button(&button);
            let prefix = command(row).split('/').next();
            let width = match prefix {
                Some("account-remove") => {
                    button.icon("trash", title);
                    button.setBordered(false);
                    button.setContentTintColor(Some(&NSColor::systemRedColor()));
                    28.
                }
                Some("account-launch") => {
                    button.icon("terminal", title);
                    38.
                }
                _ => {
                    button.sizeToFit();
                    (button.frame().size.width + 6.).min(self.width)
                }
            };
            if x + width > self.width + Self::PAD + 1. {
                self.y += height + 5.;
                x = Self::PAD;
            }
            button.setFrame(rect(x, self.y, width, height));
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!("{label} · {title}"))));
            self.view.addSubview(&button);
            x += width + 6.;
        }
        self.y += height + 8.;
        self.separator();
    }
}

impl Shell {
    pub(in super::super) fn dismiss_accounts(&self) {
        if self.account_window.dismissed.replace(true) {
            return;
        }
        self.cancel_sheet();
        self.account_window.erase();
        self.dispatch(DesktopAction::Command("account-close".into()));
    }
}

impl Button {
    /// AppKit skips button-only loops when system-wide Full Keyboard Access
    /// is off. Honor Tab and Shift-Tab within this window's explicit chain.
    pub(in super::super) fn account_tab(&self, backwards: bool) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        let mut moved = false;
        super::super::active(|shell| {
            if window != shell.account_window.window || window.attachedSheet().is_some() {
                return;
            }
            // SAFETY: On the main thread, the retained account window owns all
            // views of the explicit key loop set after the last render.
            let next = unsafe {
                if backwards {
                    self.previousKeyView()
                } else {
                    self.nextKeyView()
                }
            };
            if let Some(button) = next.and_then(|v| v.downcast::<Button>().ok())
                && button.isEnabled()
                && !button.isHiddenOrHasHiddenAncestor()
                && button.window().as_ref() == Some(&window)
                && window.makeFirstResponder(Some(&button))
            {
                button.scrollRectToVisible(button.bounds());
                moved = true;
            }
        });
        moved
    }
}
