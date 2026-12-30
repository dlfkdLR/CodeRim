//! The account window does not own the settings navigation stack. Its body
//! may outlive a verification request, so never retain previous labels on close.
use super::super::Shell;
use super::*;
use objc2::Message;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSNotification;
use std::cell::RefCell;

pub(in super::super) struct Accounts {
    pub(in super::super) window: Retained<NSWindow>,
    pub(in super::super) scroll: Retained<NSScrollView>,
    dismissed: Cell<bool>,
    suggested_size: Cell<Option<NSSize>>,
    navigation: RefCell<ReviewNavigation>,
}

// The identity check can replace the list before the actual review arrives.
// Keep only an action and its position, never an old view or account label.
struct ProfilePosition {
    action: DesktopAction,
    offset: f64,
}

#[derive(Default)]
struct ReviewNavigation {
    provider: String,
    reviewing: bool,
    origin: Option<ProfilePosition>,
}

impl ReviewNavigation {
    fn transition(
        &mut self,
        provider: &str,
        reviewing: bool,
        focused: Option<ProfilePosition>,
    ) -> Option<ProfilePosition> {
        if self.provider != provider {
            self.provider = provider.to_owned();
            self.origin = None;
        } else if !self.reviewing && reviewing {
            self.origin = focused;
        }
        self.reviewing = reviewing;
        if reviewing { None } else { self.origin.take() }
    }
}

fn command(row: &Row) -> &str {
    match &row.action {
        Some(DesktopAction::Command(c)) => c,
        _ => "",
    }
}

// The official login review reuses account-login/<key> to recheck sessions.
// Its detail is guidance, never a profile name.
fn profile_key(row: &Row, reviewing: bool) -> Option<&str> {
    if reviewing {
        return None;
    }
    let (kind, key) = command(row).split_once('/')?;
    matches!(
        kind,
        "account-more"
            | "account-view"
            | "account-switch"
            | "account-monitor"
            | "account-launch"
            | "account-login"
            | "account-remove"
    )
    .then_some(key)
}

fn retry_review(row: &Row, reviewing: bool) -> bool {
    reviewing && (command(row) == "account-recheck" || command(row).starts_with("account-login/"))
}

// A monitored workspace can still be switched into the default login.
// Missing and paused selections have no disclosure. Keep their warnings.
fn monitored_profile<'a>(rows: &'a [Row], selected: Option<&str>) -> Option<(&'a str, &'a str)> {
    let selected = selected?;
    rows.iter().find_map(|row| {
        let key = command(row).strip_prefix("account-more/")?;
        (key == selected).then_some((key, row.detail.as_str()))
    })
}

fn matches_local(row: &Row, account: &coderim_presentation::LocalLogin, use_default: bool) -> bool {
    let profile = &account.profile;
    account.verified
        && !use_default
        && (row.detail == profile.title
            || row.detail == format!("{} · {}", profile.title, profile.detail))
}

fn button_size(button: &Button, scale: f64) {
    if scale > 1.1 {
        button.setControlSize(NSControlSize::Large);
        button.setFont(Some(&NSFont::systemFontOfSize((13. * scale).min(17.))));
    }
    button.sizeToFit();
}

fn page_direction(code: u16, flags: NSEventModifierFlags) -> Option<f64> {
    // Function is present on laptop page keys. Leave shortcuts, including
    // VoiceOver's Control-Option combinations, to the normal responder chain.
    if flags.intersects(
        NSEventModifierFlags::Command
            | NSEventModifierFlags::Control
            | NSEventModifierFlags::Option
            | NSEventModifierFlags::Shift,
    ) {
        return None;
    }
    match code {
        116 => Some(-1.), // Page Up
        121 => Some(1.),  // Page Down
        _ => None,
    }
}

define_class!(
    // SAFETY: NSWindow is subclassable. Forward all events except a handled
    // page key to its standard sendEvent: implementation on the main thread.
    #[unsafe(super = NSWindow)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustAccountWindow"]
    struct AccountWindow;

    impl AccountWindow {
        #[unsafe(method(sendEvent:))]
        fn send_event(&self, event: &NSEvent) {
            if event.r#type() == NSEventType::KeyDown
                && let Some(direction) = page_direction(event.keyCode(), event.modifierFlags())
                && self.attachedSheet().is_none()
                && self.page_from_fixed_button(direction)
            {
                return;
            }
            // SAFETY: The unchanged event belongs to this NSWindow.
            unsafe { let _: () = msg_send![super(self), sendEvent: event]; }
        }
    }
);

impl AccountWindow {
    // A blocked sign-in review has only static text in the document. Its
    // Cancel and retry buttons sit outside the scroll view's responder chain.
    fn page_from_fixed_button(&self, direction: f64) -> bool {
        let Some(button) = self
            .firstResponder()
            .and_then(|r| r.downcast::<Button>().ok())
        else {
            return false;
        };
        let Some(root) = self.contentView() else {
            return false;
        };
        let Some(scroll) = root
            .subviews()
            .iter()
            .find_map(|v| v.downcast::<NSScrollView>().ok())
        else {
            return false;
        };
        if !button.isEnabled()
            || button.isHiddenOrHasHiddenAncestor()
            || !button.isDescendantOf(&root)
            || button.isDescendantOf(&scroll)
        {
            return false;
        }
        let Some(doc) = scroll.documentView() else {
            return false;
        };
        let visible = scroll.documentVisibleRect();
        let height = visible.size.height;
        let bottom = doc.bounds().size.height - height;
        if height <= 0. || bottom <= 0. {
            return false;
        }
        // Keep at least one line of large text in common between pages.
        let step = (height - scroll.verticalPageScroll().max(28.)).max(height / 2.);
        let y = visible.origin.y + step * direction;
        let clip = scroll.contentView();
        clip.scrollToPoint(NSPoint::new(visible.origin.x, y.clamp(0., bottom)));
        scroll.reflectScrolledClipView(&clip);
        true
    }
}

impl Accounts {
    pub(in super::super) fn new(mtm: MainThreadMarker, delegate: &Delegate) -> Self {
        let frame = rect(0., 0., 560., 400.);
        // SAFETY: Use NSWindow's designated initializer and keep ownership
        // across closes so the same account window can be reopened.
        let window = unsafe {
            let style = NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Resizable;
            let window: Retained<AccountWindow> = msg_send![AccountWindow::alloc(mtm),
                initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false
            ];
            window.setReleasedWhenClosed(false);
            window.into_super()
        };
        window.setContentMinSize(NSSize::new(500., 300.));
        window.setContentView(Some(&backdrop(mtm, frame)));
        window.center();
        window.setDelegate(Some(ProtocolObject::from_ref(delegate)));
        let scroll = NSScrollView::new(mtm);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(false);
        Self {
            window,
            scroll,
            dismissed: Cell::new(false),
            suggested_size: Cell::new(Some(frame.size)),
            navigation: RefCell::default(),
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
    // A screen reader can retain a button after AppKit replaces its page.
    // Retire every old action before installing the next account's controls.
    fn retire(&self) -> Option<Retained<Button>> {
        let mut expanded = None;
        for view in [self.scroll.documentView(), self.window.contentView()]
            .into_iter()
            .flatten()
        {
            for child in view.subviews().iter() {
                if let Some(button) = child.downcast_ref::<Button>() {
                    if button.isAccessibilityExpanded() {
                        expanded = Some(button.retain());
                    }
                    button.setEnabled(false);
                    button.setAccessibilityElement(false);
                    button.setAccessibilityLabel(None);
                    button.setAccessibilityHelp(None);
                    button.setToolTip(None);
                } else if let Some(field) = child.downcast_ref::<NSTextField>() {
                    field.setAccessibilityElement(false);
                    field.setAccessibilityLabel(None);
                    field.setStringValue(ns_string!(""));
                }
            }
        }
        expanded
    }
    fn erase(&self) {
        self.navigation.take();
        self.stop_motion();
        self.retire();
        self.window.makeFirstResponder(None);
        self.window.setInitialFirstResponder(None);
        self.scroll.setDocumentView(None);
        if let Some(root) = self.window.contentView() {
            for v in root.subviews().iter() {
                v.removeFromSuperview();
            }
        }
        self.window.orderOut(None);
    }
    pub(in super::super) fn stop_motion(&self) {
        if let Some(layer) = self.scroll.layer() {
            layer.removeAnimationForKey(ns_string!("opacity"));
        }
    }
    pub(in super::super) fn close(&self) {
        self.window.setDelegate(None);
        self.erase();
        self.window.close();
    }
    // Size the hidden window once per opening. Updates, reviews and live
    // sign-in checks must never move controls under the user's pointer.
    fn size_for_open(&self, account: &coderim_presentation::AccountPanel, scale: f64) {
        let Some(last) = self.suggested_size.get() else {
            return;
        };
        let Some(root) = self.window.contentView() else {
            return;
        };
        if root.bounds().size != last {
            // A manual resize always wins on subsequent opens.
            self.suggested_size.set(None);
            return;
        }
        let single = !account.reviewing
            && account.local.is_some()
            && !account.rows.iter().any(|r| profile_key(r, false).is_some());
        let height = if single {
            (300. + (scale - 1.) * 160.).ceil()
        } else {
            400.
        };
        let size = NSSize::new(last.width, height);
        if size != last {
            self.suggested_size.set(Some(size));
            self.window.setContentSize(size);
        }
    }

    pub(in super::super) fn render(&self, model: &DesktopState, reset: bool) {
        let scale = system_scale();
        if reset
            && !self.window.isVisible()
            && !self.dismissed.get()
            && let Some(account) = &model.accounts
        {
            self.size_for_open(account, scale);
        }
        self.render_scaled(model, reset, scale);
    }
    pub(in super::super) fn render_scaled(&self, model: &DesktopState, reset: bool, scale: f64) {
        use objc2_app_kit::NSAppearanceCustomization;
        self.window
            .effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
                self.render_in_appearance(model, reset, scale)
            }));
    }

    fn render_in_appearance(&self, model: &DesktopState, reset: bool, scale: f64) {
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
        let reviewing = account.busy || account.reviewing;
        let position = focused.as_ref().and_then(|button| {
            if !reviewing || !button.isDescendantOf(&self.scroll) {
                return None;
            }
            let action = button.settings_action()?;
            matches!(&action, DesktopAction::Command(cmd) if cmd.starts_with("account-")).then(
                || ProfilePosition {
                    action,
                    offset: button.frame().origin.y - previous,
                },
            )
        });
        let origin =
            self.navigation
                .borrow_mut()
                .transition(&account.provider, reviewing, position);
        self.window.setAutorecalculatesKeyViewLoop(false);
        let prior_expanded = self.retire();
        for v in root.subviews().iter() {
            v.removeFromSuperview();
        }
        let ko = model.ko;
        let NSSize {
            width: w,
            height: h,
        } = root.bounds().size;
        let vendor = if account.provider == "codex" {
            "Codex"
        } else {
            "Claude Code"
        };
        let caption = if account.signing_in {
            if ko {
                format!("{vendor} 로그인")
            } else {
                format!("Sign in to {vendor}")
            }
        } else {
            format!("{vendor} {}", localized(ko, "계정", "Accounts"))
        };
        self.window.setTitle(&NSString::from_str(&caption));
        let title = label(
            mtm,
            &caption,
            &NSFont::systemFontOfSize_weight(18. * scale, 0.3),
            &NSColor::labelColor(),
        );
        let header = (28. * scale).max(32.);
        let control_height = 30. * scale.min(1.25);
        let can_sign_in = account.rows.iter().any(|r| command(r) == "account-new");
        let mut title_width = w - 44.;
        let mut footer_keys = vec![];
        if can_sign_in {
            let add = Button::new(
                mtm,
                localized(ko, "＋ 계정 추가…", "＋ Add Account…"),
                NSRect::ZERO,
                Click::Send(DesktopAction::Command("account-new".into())),
                false,
            );
            button_size(&add, scale);
            let width = (add.frame().size.width + 8.).min(w - 244.);
            title_width -= width + 8.;
            add.setFrame(rect(w - 20. - width, h - 12. - header, width, header));
            add.setAccessibilityHelp(Some(&NSString::from_str(localized(
                ko,
                "프로필을 자동으로 만들고 공식 로그인을 엽니다. 기본 계정은 그대로 유지됩니다.",
                "Create a separate profile and sign in with the official tool. Your default account stays the same.",
            ))));
            root.addSubview(&add);
            footer_keys.push("account-new");
        }
        title.sizeToFit();
        let natural = title.frame().size.width;
        if natural > title_width {
            title.setFont(Some(&NSFont::systemFontOfSize_weight(
                18. * scale * (title_width - 4.) / natural,
                0.3,
            )));
        }
        title.setFrame(rect(22., h - header - 12., title_width, header));
        root.addSubview(&title);
        let status = if account.signing_in
            && account
                .rows
                .iter()
                .any(|r| command(r).starts_with("account-copy/"))
        {
            localized(
                ko,
                "5분 안에 로그인하세요. 두 주소는 공유하지 마세요.",
                "Sign in within 5 minutes. Keep both links private.",
            )
        } else if account.busy {
            localized(ko, "계정 확인 중…", "Checking account…")
        } else if model.status.starts_with("CodeRim Preview") {
            ""
        } else {
            &model.status
        };
        let mut long_status = false;
        let fh = if status.is_empty() {
            0.
        } else {
            let footer = NSTextField::wrappingLabelWithString(&NSString::from_str(status), mtm);
            footer.setFont(Some(&NSFont::systemFontOfSize(11. * scale)));
            footer.setTextColor(Some(&NSColor::secondaryLabelColor()));
            let fh = fit_label(&footer, w - 44., 18.);
            if fh > h * 0.22 {
                long_status = true;
                0.
            } else {
                footer.setFrame(rect(22., 11., w - 44., fh));
                footer.setAccessibilityLabel(Some(&NSString::from_str(status)));
                root.addSubview(&footer);
                fh + 5.
            }
        };
        let mut left = 20.;
        let mut cancel = None;
        let mut retry = None;
        for row in &account.rows {
            let id = command(row);
            let button_title = match id {
                _ if account.local.is_some()
                    && matches!(
                        id.split('/').next(),
                        Some("account-save" | "account-default")
                    ) =>
                {
                    footer_keys.push(id);
                    continue;
                }
                "account-save" => localized(ko, "기본 계정 저장", "Save Default"),
                "account-add" => localized(ko, "로그인 폴더 열기…", "Open signed-in folder…"),
                "account-cancel" if account.signing_in => {
                    localized(ko, "로그인 취소", "Cancel sign-in")
                }
                "account-cancel" if account.busy => localized(ko, "취소", "Cancel"),
                "account-cancel" => &row.title,
                "cancel" if account.reviewing => &row.title,
                _ if retry_review(row, account.reviewing) => {
                    retry = Some(row);
                    &row.title
                }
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
            button_size(&button, scale);
            let width = (button.frame().size.width + 8.).min(w - 122. - left);
            let x = if account.signing_in {
                w - 20. - width
            } else {
                left
            };
            button.setFrame(rect(x, fh + 12., width, control_height));
            button.setAccessibilityHelp(Some(&NSString::from_str(&row.detail)));
            if matches!(id, "account-cancel" | "cancel") {
                cancel = Some(button.clone());
            }
            root.addSubview(&button);
            left += width + 8.;
        }
        let done = Button::new(
            mtm,
            localized(ko, "완료", "Done"),
            NSRect::ZERO,
            Click::Send(DesktopAction::Command("account-close".into())),
            false,
        );
        button_size(&done, scale);
        done.setFrame(rect(w - 101., fh + 12., 82., control_height));
        let escape = cancel.as_ref().unwrap_or(&done);
        escape.setKeyEquivalent(ns_string!("\u{1b}"));
        escape.setKeyEquivalentModifierMask(objc2_app_kit::NSEventModifierFlags::empty());
        if !account.signing_in {
            root.addSubview(&done);
        }
        let bottom = fh + control_height + 24.;
        let line = NSView::initWithFrame(NSView::alloc(mtm), rect(22., bottom - 2., w - 44., 1.));
        color(&line, &NSColor::separatorColor(), 0.);
        root.addSubview(&line);
        self.scroll
            .setFrame(rect(0., bottom, w, h - bottom - header - 14.));
        root.addSubview(&self.scroll);
        // AppKit can switch scroller styles after the window is created.
        // Reserve the legacy track even on a short review so the profile
        // list uses the same wrapping width when it returns.
        self.scroll
            .setAutohidesScrollers(self.scroll.scrollerStyle() != NSScrollerStyle::Legacy);
        let mut page = Page::new(mtm, self.scroll.contentSize(), ko, scale);
        let mut profiles = false;
        let mut revealed = None;
        let mut notes = Vec::new();
        let use_default = account.rows.iter().any(|r| command(r) == "account-default");
        let monitored = if use_default && !account.reviewing && !account.busy {
            monitored_profile(&account.rows, account.monitored.as_deref())
        } else {
            None
        };
        if long_status {
            page.account_note(status, true);
        }
        if let Some(row) = retry.filter(|r| !r.detail.is_empty()) {
            page.account_note(&row.detail, true);
        }
        if let Some(local) = &account.local {
            page.local_account(&account.provider, local, &account.rows, use_default);
        }
        let mut rows = account
            .rows
            .iter()
            .filter(|row| !footer_keys.contains(&command(row)))
            .collect::<Vec<_>>();
        if let Some((key, _)) = monitored
            && account.local.is_some()
        {
            // Pin the workspace in use. Preserve the order of the others.
            rows.sort_by_key(|row| profile_key(row, false) != Some(key));
        }
        let mut rows = rows.into_iter().peekable();
        while let Some(row) = rows.next() {
            if let Some(key) = profile_key(row, account.reviewing || account.busy) {
                let mut group = vec![row];
                while let Some(next) = rows.next_if(|n| profile_key(n, false) == Some(key)) {
                    group.push(next);
                }
                if !profiles {
                    let count = account
                        .rows
                        .iter()
                        .filter(|r| command(r).starts_with("account-more/"))
                        .count();
                    page.saved_heading(count);
                    profiles = true;
                }
                let active = monitored.is_some_and(|(id, _)| id == key);
                if let Some((button, frame)) =
                    page.account_group(&row.detail, &group, active, account.provider == "codex")
                    && prior_expanded
                        .as_ref()
                        .is_none_or(|old| !button.same_control(old))
                {
                    revealed = Some(frame);
                }
            } else if account.signing_in && page.short_accounts() && row.action.is_some() {
                page.compact_sign_in(row);
            } else if account.reviewing && row.action.is_some() {
                page.review_action(row);
            } else if account.reviewing && page.short_accounts() {
                page.review_note(row);
            } else if !account.reviewing
                && !account.busy
                && row.action.is_none()
                && let Some(local) = &account.local
            {
                // Keep the live identity and saved profiles together. Move
                // explanatory copy below them, skipping an identical label.
                if !matches_local(row, local, use_default) {
                    notes.push(row);
                }
            } else {
                page.row(row);
            }
        }
        if !profiles && !use_default && account.local.as_ref().is_some_and(|l| l.verified) {
            let message = if account
                .rows
                .iter()
                .any(|r| command(r).split('/').next() == Some("account-save"))
            {
                localized(
                    ko,
                    "현재 로그인은 자동으로 표시됩니다. 여러 계정을 사용할 때만 따로 저장하세요.",
                    "Your sign-in appears automatically. Save a profile to switch between accounts.",
                )
            } else {
                localized(
                    ko,
                    "현재 로그인은 자동으로 표시됩니다.",
                    "Your sign-in appears automatically.",
                )
            };
            page.account_note(message, false);
        }
        for note in notes {
            if let Some((_, workspace)) = monitored
                && note.detail
                    == format!("{} · {workspace}", localized(ko, "감시 중", "Monitoring"))
            {
                continue;
            }
            let text = if note.detail.is_empty() {
                note.title.clone()
            } else {
                format!("{} · {}", note.title, note.detail)
            };
            page.account_note(&text, false);
        }
        let controls: Vec<_> = page
            .view
            .subviews()
            .iter()
            .chain(root.subviews().iter())
            .filter_map(|v| v.downcast::<Button>().ok())
            .filter(|b| b.isEnabled() && !b.isHidden())
            .collect();
        let mut top = if reset { 0. } else { previous };
        let restored = origin.and_then(|origin| {
            let target = controls.iter().find(|b| b.sends(&origin.action))?;
            top = (target.frame().origin.y - origin.offset).max(0.);
            Some(target)
        });
        page.finish(&self.scroll, top);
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
            let fallback = cancel.as_ref().unwrap_or(first);
            self.window
                .setInitialFirstResponder(Some(restored.unwrap_or(fallback)));
            if let Some(target) = restored {
                if self.window.makeFirstResponder(Some(target)) {
                    target.scrollRectToVisible(target.bounds());
                }
            } else if let Some(old) = focused {
                let next = controls
                    .iter()
                    .find(|b| !reset && b.same_control(&old))
                    .unwrap_or(fallback);
                self.window.makeFirstResponder(Some(next));
            }
        }
        if restored.is_none()
            && !reset
            && let Some(frame) = revealed
            && let Some(doc) = self.scroll.documentView()
        {
            doc.scrollRectToVisible(frame);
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
    // A 500 × 300 window with large text has less than 185 pt of scrollable
    // content in view. Keep the saved count and the first workspace in reach.
    fn short_accounts(&self) -> bool {
        self.view.bounds().size.height < 220. * self.scale
    }

    fn saved_heading(&mut self, count: usize) {
        let title = match (self.ko, count) {
            (_, 0) => localized(self.ko, "저장한 프로필", "Saved profiles").into(),
            (true, _) => format!("저장한 프로필 {count}개"),
            (false, _) => format!("Saved profiles ({count})"),
        };
        if !self.short_accounts() {
            return self.group_title(&title);
        }
        let field = self.wrapped(
            &title,
            12.,
            0.28,
            &NSColor::secondaryLabelColor(),
            rect(Self::PAD, self.y + 9., self.width, 17. * self.scale),
        );
        self.y += 11. + field.frame().size.height;
    }

    fn account_note(&mut self, text: &str, important: bool) {
        let color = if important {
            NSColor::labelColor()
        } else {
            NSColor::secondaryLabelColor()
        };
        let field = self.wrapped(
            text,
            if important { 13. } else { 12. },
            if important { 0.18 } else { 0. },
            &color,
            rect(Self::PAD, self.y + 10., self.width, 17. * self.scale),
        );
        self.y += field.frame().size.height + 10.;
    }

    fn review_note(&mut self, row: &Row) {
        self.y += 5.;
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
                rect(Self::PAD, self.y, self.width, size * self.scale + 4.),
            );
            self.y += label.frame().size.height + 1.;
        }
        self.y += 4.;
        self.separator();
    }

    // Give each action a single instruction at large type in a short window.
    // Keep error and copy feedback visible even when the headings are omitted.
    fn compact_sign_in(&mut self, row: &Row) {
        let button = self.profile_button(row, row.button_title(self.ko), &row.title);
        button.setAccessibilityHelp(Some(&NSString::from_str(&row.detail)));
        let width = (button.frame().size.width + 8.).min(self.width * 0.45);
        let height = 30. * self.scale.min(1.25);
        let label = self.wrapped(
            &row.detail,
            12.,
            0.,
            &NSColor::labelColor(),
            rect(
                Self::PAD,
                self.y,
                self.width - width - 14.,
                17. * self.scale,
            ),
        );
        let mut frame = label.frame();
        let space = (self.view.bounds().size.height - 14.) / 3.;
        let mid = self.y + 0.5 * space.max(frame.size.height.max(height) + 4.);
        frame.origin.y = mid - frame.size.height / 2.;
        label.setFrame(frame);
        button.setFrame(rect(
            Self::PAD + self.width - width,
            mid - height / 2.,
            width,
            height,
        ));
        self.view.addSubview(&button);
        self.y = mid * 2. - self.y;
        self.separator();
    }

    fn review_action(&mut self, row: &Row) {
        if !row.detail.is_empty() {
            self.account_note(&row.detail, true);
        }
        let button = self.profile_button(row, &row.title, "");
        button.setAccessibilityHelp(Some(&NSString::from_str(&row.detail)));
        let width = (button.frame().size.width + 8.).min(self.width);
        let height = 30. * self.scale.min(1.25);
        button.setFrame(rect(Self::PAD, self.y + 8., width, height));
        self.view.addSubview(&button);
        self.y += height + 10.;
    }

    fn local_account(
        &mut self,
        id: &str,
        account: &coderim_presentation::LocalLogin,
        rows: &[Row],
        use_default: bool,
    ) {
        let local = &account.profile;
        let short = self.short_accounts() && account.verified;
        let detail = if short {
            let status = if use_default {
                localized(self.ko, "기본 로그인", "Default sign-in")
            } else {
                localized(self.ko, "이 Mac에서 사용 중", "In use on this Mac")
            };
            if local.detail.is_empty() {
                status.to_owned()
            } else {
                format!("{} · {status}", local.detail)
            }
        } else {
            self.group_title(if !use_default && account.verified {
                localized(self.ko, "이 Mac · 현재 사용 중", "On this Mac · In use")
            } else {
                localized(self.ko, "이 Mac의 로그인", "Sign-in on this Mac")
            });
            local.detail.clone()
        };
        let panel = (self.panel(), self.y);
        let pad = if short { 8. } else { 12. };
        self.y += pad;
        let start = self.y;
        let leading = self.brand(id, start + 3., 28);
        let mut buttons = Vec::new();
        let identity = if local.detail.is_empty() {
            local.title.clone()
        } else {
            format!("{} · {}", local.title, local.detail)
        };
        let height = 30. * self.scale.min(1.25);
        for id in ["account-default", "account-save"] {
            let Some(row) = rows
                .iter()
                .find(|r| command(r).split('/').next() == Some(id))
            else {
                continue;
            };
            let (title, help) = if id == "account-default" {
                (
                    localized(self.ko, "기본 계정 사용…", "Use default…"),
                    localized(
                        self.ko,
                        "이 Mac의 로그인으로 돌아가기 전에 변경 내용을 확인합니다.",
                        "Review the change before using this Mac’s sign-in for monitoring.",
                    ),
                )
            } else {
                (
                    localized(self.ko, "따로 저장", "Save profile"),
                    localized(
                        self.ko,
                        "본인 확인 후 이 계정을 프로필 목록에 저장합니다.",
                        "Verify the account and keep it in the list of saved profiles.",
                    ),
                )
            };
            let button = self.profile_button(row, title, &identity);
            button.setAccessibilityHelp(Some(&NSString::from_str(help)));
            let width = (button.frame().size.width + 6.).min(self.width);
            buttons.push((button, width));
        }
        if local.action.is_some() {
            let title = localized(self.ko, "로그인 다시 확인", "Check sign-in again");
            let refresh = self.profile_button(local, title, &identity);
            refresh.icon("arrow.clockwise", title);
            refresh
                .setAccessibilityLabel(Some(&NSString::from_str(&format!("{identity} · {title}"))));
            refresh.setBordered(false);
            buttons.push((refresh, height.max(32.)));
        }
        let needed = buttons.iter().map(|(_, w)| w + 5.).sum::<f64>();
        let inline = self.width - leading - needed >= 160. * self.scale;
        let width = self.width - leading - if inline { needed + 5. } else { 0. };
        let single = short && !inline && use_default;
        let title = if single {
            format!(
                "{identity} · {}",
                localized(self.ko, "기본 로그인", "Default")
            )
        } else {
            local.title.clone()
        };
        let name = self.wrapped(
            &title,
            if single { 13. } else { 14. },
            0.28,
            &NSColor::labelColor(),
            rect(Self::PAD + leading, start, width, 20. * self.scale),
        );
        self.y += name.frame().size.height;
        if !single && !detail.is_empty() {
            let detail = self.wrapped(
                &detail,
                12.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(Self::PAD + leading, self.y + 3., width, 17. * self.scale),
            );
            self.y += detail.frame().size.height + 3.;
        }
        self.y = self
            .y
            .max(start + if inline { height.max(36.) } else { 31. });
        let (mut x, mut y) = if inline {
            (
                Self::PAD + self.width - needed,
                (self.y + start - height) / 2.,
            )
        } else {
            (Self::PAD + leading, self.y + if short { 5. } else { 8. })
        };
        for (button, width) in buttons {
            if x + width > Self::PAD + self.width + 1. {
                x = Self::PAD;
                y += height + 5.;
            }
            button.setFrame(rect(x, y, width, height));
            self.view.addSubview(&button);
            self.y = self.y.max(y + height);
            x += width + 5.;
        }
        self.y += pad;
        self.end_panel(panel);
    }

    fn account_group(
        &mut self,
        label: &str,
        group: &[&Row],
        active: bool,
        codex: bool,
    ) -> Option<(Retained<Button>, NSRect)> {
        let primary = ["account-view", "account-switch", "account-more"];
        let extra = [
            "account-launch",
            "account-login",
            "account-monitor",
            "account-remove",
        ];
        let find = |code: &str| {
            group
                .iter()
                .copied()
                .find(|r| command(r).split('/').next() == Some(code))
        };
        let height = 30. * self.scale.min(1.25);
        let pad = if self.short_accounts() { 6. } else { 9. };
        let top = self.y + pad;
        let mut buttons = Vec::new();
        let mut needed = 0.;
        let expanded = extra.iter().any(|code| find(code).is_some());
        let mut disclosure = None;
        for code in primary {
            let Some(row) = find(code) else { continue };
            let title = match code {
                "account-view" => localized(self.ko, "한도 보기", "Limits"),
                "account-switch" => localized(self.ko, "전환…", "Switch…"),
                _ => &row.title,
            };
            let button = self.profile_button(row, title, label);
            let width = if code == "account-more" {
                button.icon(
                    if expanded {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    },
                    title,
                );
                button.setBordered(false);
                button.disclosure(expanded);
                button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                    "{label} · {title}"
                ))));
                if expanded {
                    disclosure = Some(button.clone());
                }
                height.max(32.)
            } else {
                let help = if code == "account-view" {
                    localized(
                        self.ko,
                        "계정을 전환하지 않고 한도만 확인합니다.",
                        "Check limits without switching profiles.",
                    )
                } else if codex {
                    localized(
                        self.ko,
                        "Codex와 새 CLI 세션의 기본 계정을 변경합니다.",
                        "Change the default account for Codex and new CLI sessions.",
                    )
                } else {
                    localized(
                        self.ko,
                        "기본 로그인은 유지하고 모니터링할 계정을 검토합니다.",
                        "Review a change to monitoring. The default login stays the same.",
                    )
                };
                button.setAccessibilityHelp(Some(&NSString::from_str(help)));
                button.setToolTip(Some(&NSString::from_str(help)));
                button.frame().size.width + 4.
            };
            buttons.push((button, width));
            needed += width + 5.;
        }
        let inline = self.width - needed >= 175. * self.scale.min(1.25);
        let width = if inline {
            self.width - needed - 6.
        } else {
            self.width
        };
        let compact_active = active && self.short_accounts();
        let display = if compact_active {
            format!(
                "{label} · {}",
                localized(self.ko, "모니터링 중", "Monitoring")
            )
        } else {
            label.to_owned()
        };
        let title = self.wrapped(
            &display,
            13.,
            0.22,
            &NSColor::labelColor(),
            rect(Self::PAD, top + 4., width, 19. * self.scale),
        );
        self.y = top + title.frame().size.height + 6.;
        if active && !compact_active {
            let caption = self.wrapped(
                localized(self.ko, "모니터링 중", "Monitoring"),
                12.,
                0.18,
                &NSColor::secondaryLabelColor(),
                rect(Self::PAD, self.y, width, 17. * self.scale),
            );
            self.y += caption.frame().size.height;
        }
        let y = if inline {
            self.y = self.y.max(top + height);
            (top + self.y - height) / 2.
        } else {
            self.y + 4.
        };
        let mut x = if inline {
            Self::PAD + self.width - needed
        } else {
            Self::PAD
        };
        for (button, width) in buttons {
            button.setFrame(rect(x, y, width, height));
            self.view.addSubview(&button);
            x += width + 5.;
        }
        self.y = self.y.max(y + height);
        let mut left = Self::PAD;
        let mut line = self.y + 4.;
        for code in extra {
            let Some(row) = find(code) else { continue };
            let title = match code {
                "account-launch" => localized(self.ko, "CLI 열기…", "Open CLI…"),
                "account-monitor" => localized(self.ko, "모니터링만 변경…", "Monitor only…"),
                "account-login" => localized(self.ko, "기본 로그인 전환…", "Change default…"),
                _ => localized(self.ko, "저장 해제…", "Forget…"),
            };
            let button = self.profile_button(row, title, label);
            if code == "account-remove" {
                button.setContentTintColor(Some(&NSColor::systemRedColor()));
            }
            let width = (button.frame().size.width + 4.).min(self.width);
            if left + width > Self::PAD + self.width + 1. {
                left = Self::PAD;
                line += height + 4.;
            }
            button.setFrame(rect(left, line, width, height));
            self.view.addSubview(&button);
            self.y = line + height;
            left += width + 5.;
        }
        self.y += pad;
        self.separator();
        disclosure.map(|button| (button, rect(Self::PAD, top, self.width, self.y - top - 3.)))
    }

    fn profile_button(&self, row: &Row, title: &str, label: &str) -> Retained<Button> {
        let action = row.action.clone().expect("grouped profile command");
        let button = Button::new(self.mtm, title, NSRect::ZERO, Click::Send(action), false);
        button_size(&button, self.scale);
        if !label.is_empty() {
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!("{label} · {title}"))));
        }
        button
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

#[test]
fn review_returns_to_the_same_workspace_only_once_and_only_within_a_provider() {
    let mut history = ReviewNavigation::default();
    let action = DesktopAction::Command("account-view/11".into());
    let position = || {
        Some(ProfilePosition {
            action: action.clone(),
            offset: 48.,
        })
    };
    assert!(history.transition("codex", false, None).is_none());
    assert!(history.transition("codex", true, position()).is_none()); // checking
    assert!(history.transition("codex", true, None).is_none()); // review
    let saved = history.transition("codex", false, None).unwrap();
    assert_eq!(saved.action, action);
    assert_eq!(saved.offset, 48.);
    assert!(history.transition("codex", false, None).is_none());
    assert!(history.transition("codex", true, position()).is_none());
    assert!(history.transition("claude", false, None).is_none());
    assert!(history.transition("codex", false, None).is_none());
}

#[test]
fn account_review_pages_without_intercepting_shortcuts_or_other_keys() {
    use NSEventModifierFlags as Flags;
    for flags in [Flags::empty(), Flags::Function] {
        assert_eq!(page_direction(116, flags), Some(-1.));
        assert_eq!(page_direction(121, flags), Some(1.));
        for code in [36, 48, 49, 53, 125, 126] {
            assert_eq!(page_direction(code, flags), None);
        }
    }
    for flags in [
        Flags::Command,
        Flags::Shift,
        Flags::Control,
        Flags::Option,
        Flags::Control | Flags::Option,
    ] {
        for code in [116, 121] {
            assert_eq!(page_direction(code, flags | Flags::Function), None);
        }
    }
}

#[test]
fn account_review_preserves_session_check_instead_of_rendering_a_profile() {
    let row = |id: &str| Row {
        title: "작업 상태 다시 확인".into(),
        detail: "세션을 마친 후 다시 확인하세요.".into(),
        action: Some(DesktopAction::Command(id.into())),
    };
    let blocked = row("account-login/example");
    assert_eq!(profile_key(&blocked, false), Some("example"));
    assert!(!retry_review(&blocked, false));
    assert_eq!(profile_key(&blocked, true), None);
    assert!(retry_review(&blocked, true));
    assert!(retry_review(&row("account-recheck"), true));
    assert!(!retry_review(&row("account-login-confirm"), true));
    assert!(profile_key(&row("unrelated/id"), false).is_none());
}

#[test]
fn account_review_pins_only_an_available_monitored_workspace() {
    let row = |id: &str| Row {
        title: "More".into(),
        detail: "alex@example.invalid · Team".into(),
        action: Some(DesktopAction::Command(id.into())),
    };
    let mut rows = vec![
        row("account-more/first"),
        row("account-switch/first"),
        row("account-login/first"),
    ];
    assert_eq!(monitored_profile(&rows, Some("second")), None);
    rows.push(row("account-more/second"));
    rows.push(row("account-switch/second"));
    assert_eq!(
        monitored_profile(&rows, Some("second")),
        Some(("second", "alex@example.invalid · Team"))
    );
}

#[test]
fn account_review_only_hides_a_duplicate_verified_default_identity() {
    let mut account = coderim_presentation::LocalLogin {
        verified: true,
        profile: Row {
            title: "alex@example.invalid".into(),
            detail: "Workspace 1".into(),
            action: None,
        },
    };
    let mut monitoring = Row {
        title: "Monitoring now".into(),
        detail: "alex@example.invalid · Workspace 1".into(),
        action: None,
    };
    assert!(matches_local(&monitoring, &account, false));
    assert!(!matches_local(&monitoring, &account, true));
    monitoring.detail = "alex@example.invalid · Workspace 2".into();
    assert!(!matches_local(&monitoring, &account, false));
    account.verified = false;
    monitoring.detail = account.profile.title.clone();
    assert!(!matches_local(&monitoring, &account, false));
}
