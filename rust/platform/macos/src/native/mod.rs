use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use coderim_presentation::{DesktopAction, DesktopState, Section};
use dispatch2::DispatchQueue;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSEvent,
    NSEventModifierFlags, NSEventType, NSMenuItem, NSScreen, NSSearchField, NSToolbarDelegate,
    NSWindowDelegate, NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
    NSWorkspaceDidWakeNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSNotification, NSObject, NSObjectProtocol, NSPoint, NSURL,
};

mod brand;
mod button;
mod chart;
pub mod desktop;
mod effects;
mod focus;
mod menu;
mod notch;
mod notifications;
mod services;
mod settings;
mod smoke;
mod widgets;
pub use smoke::{self_test, verify_flow, verify_layout};

/// Paired with compat/baseline/macos/PanelReference.swift. The benchmark uses
/// the release panel, without the engine, accounts, menu, or user settings.
#[cfg(feature = "panel-bench")]
pub fn synthetic_panel() -> Result<(), String> {
    use std::io::Write;
    if std::env::var("CODERIM_SYNTHETIC_PANEL").as_deref() != Ok("1") {
        return Err("Start with the synthetic panel benchmark".into());
    }
    // SAFETY: This dedicated child process has no alarm handler. Limit the
    // panel's lifetime if its measurement harness exits unexpectedly.
    unsafe { libc::alarm(1800) };
    let mtm = MainThreadMarker::new().ok_or("Main thread required")?;
    autoreleasepool(|_| {
        let app = NSApplication::sharedApplication(mtm);
        let _ = app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        app.finishLaunching();
        let notch = notch::Notch::new(mtm);
        notch.render(&DesktopState::sample());
        if !notch.panel.isVisible() || notch.surface.bounds().size.width <= 0. {
            return Err("Missing synthetic panel".into());
        }
        notch.panel.setIgnoresMouseEvents(true);
        notch.surface.layoutSubtreeIfNeeded();
        notch.panel.display();
        notch.panel.setAlphaValue(0.);
        std::io::stdout()
            .write_all(b"READY\n")
            .map_err(|e| e.to_string())?;
        app.run();
        notch.hide();
        Ok(())
    })
}

// The main queue may still contain messages posted by a previous run when an
// embedding process reopens the preview. Associate each message with its owner.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static ACTIVE: RefCell<Option<Rc<Shell>>> = const { RefCell::new(None) };
}

fn active(f: impl FnOnce(&Shell)) {
    // Do not hold a RefCell borrow while AppKit may synchronously reenter.
    let owner = ACTIVE.with(|value| value.borrow().clone());
    if let Some(shell) = owner.filter(|shell| !shell.closing.get()) {
        f(&shell);
    }
}

fn enqueue(id: u64, f: impl FnOnce(&Shell) + Send + 'static) {
    DispatchQueue::main().exec_async(move || {
        active(|shell| {
            if shell.id == id {
                f(shell)
            }
        })
    });
}

fn after(id: u64, delay: Duration, f: impl FnOnce(&Shell) + Send + 'static) {
    if let Ok(when) = delay.try_into() {
        let _ = DispatchQueue::main().after(when, move || {
            active(|shell| {
                if shell.id == id {
                    f(shell)
                }
            })
        });
    }
}

fn localized(ko: bool, korean: &'static str, english: &'static str) -> &'static str {
    if ko { korean } else { english }
}

define_class!(
    // SAFETY: This NSObject subclass has no manually managed Objective-C ivars.
    // It is allocated on the application thread and its selectors below match
    // NSApplicationDelegate, NSWindowDelegate and NSNotificationCenter.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "CodeRimRustApplicationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launch(&self, _: &NSNotification) {
            active(Shell::start);
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn became_active(&self,_:&NSNotification) {
            active(Shell::read_host_status);
        }

        #[unsafe(method(applicationDidChangeScreenParameters:))]
        fn screens_changed(&self, _: &NSNotification) {
            active(|shell| { if let Some(settings)=shell.settings.get(){settings::constrain(&settings.window);} settings::constrain(&shell.account_window.window); shell.reposition(); });
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn keep_running(&self, _: &NSApplication) -> bool { false }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, visible: bool) -> bool {
            active(|shell| if visible || shell.settings.get().is_some_and(|settings|settings.window.isVisible()) {
                shell.show_settings();
            } else {
                shell.open(Section::Usage);
            });
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn terminate(&self, _: &NSNotification) {
            active(Shell::shutdown);
        }

        #[unsafe(method(application:openURLs:))]
        fn urls(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            use coderim_presentation::widget::{Route, USAGE};
            // Treat the system URL event as untrusted. Dispatch at most
            // one navigation, then recheck live registration in the engine.
            if let Some(action) = urls.iter().find_map(|url| {
                let input = url.absoluteString()?.to_string();
                if input == USAGE {
                    return Some(DesktopAction::OpenSection(Section::Usage));
                }
                Route::parse(&input, |id| coderim_contracts::provider(id).is_some())
                    .map(DesktopAction::OpenWidget)
            }) {
                active(|shell| shell.dispatch(action));
            }
        }
    }

    unsafe impl NSToolbarDelegate for Delegate {
        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn toolbar_default_item_identifiers(&self, _: &objc2_app_kit::NSToolbar) -> objc2::rc::Retained<NSArray<objc2_foundation::NSString>> {
            settings::toolbar_ids()
        }
        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn toolbar_allowed_item_identifiers(&self, _: &objc2_app_kit::NSToolbar) -> objc2::rc::Retained<NSArray<objc2_foundation::NSString>> {
            settings::toolbar_ids()
        }
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn toolbar_item_for_item_identifier_will_be_inserted_into_toolbar(&self, _: &objc2_app_kit::NSToolbar, id: &objc2_foundation::NSString, _: bool) -> Option<objc2::rc::Retained<objc2_app_kit::NSToolbarItem>> {
            settings::toolbar_item(self,id)
        }
    }

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowDidResize:))]
        fn resize(&self, note: &NSNotification) {
            active(|shell| {
                let model=shell.model.borrow();
                if shell.account_window.owns(note) {shell.account_window.render(&model,false);}
                else if let Some(settings)=shell.settings.get() {settings.render(&model, false);}
            });
        }
        #[unsafe(method(windowWillClose:))]
        fn close_accounts(&self,note:&NSNotification){
            active(|shell|{
                if shell.account_window.owns(note) { shell.dismiss_accounts(); }
                else if let Some(settings) = shell.settings.get()
                    && note.object().and_then(|v| v.downcast::<objc2_app_kit::NSWindow>().ok()).as_ref() == Some(&settings.window)
                {
                    settings.motion_changed(&shell.model.borrow(), true);
                }
            });
        }
    }

    impl Delegate {
        // Target/action senders are set explicitly by this adapter.
        #[unsafe(method(codeRimBack:))]
        fn back(&self, _: &objc2_app_kit::NSToolbarItem) {
            active(|shell| {
                let action = {
                    let model = shell.model.borrow();
                    if model.reviewing || shell.settings.window.attachedSheet().is_some() || settings::composing(&shell.settings.search) { return; }
                    if model.selected_provider.is_some() && model.section == Section::Providers {
                        if model.rows.first().and_then(|r|r.action.as_ref())==Some(&DesktopAction::OpenSection(Section::Notch)){
                            DesktopAction::OpenSection(Section::Notch)
                        } else {
                            DesktopAction::OpenSection(Section::Providers)
                        }
                    } else if model.usage.as_ref().is_some_and(|p| p.can_go_back) {
                        DesktopAction::Command("usage/back".into())
                    } else { return; }
                };
                shell.dispatch(action);
            });
        }
        #[unsafe(method(codeRimScope:))]
        fn scope(&self, sender: &objc2_app_kit::NSPopUpButton) {
            active(|shell| {
                if shell.settings.editing_allowed() && shell.model.borrow().usage.as_ref().is_some_and(|p|p.can_choose_scope) {
                    let command = if sender.indexOfSelectedItem() == 1 {"usage/search/usage"} else {"usage/search/sessions"};
                    shell.dispatch(DesktopAction::Command(command.into()));
                }
            });
        }
        #[unsafe(method(codeRimSidebar:))]
        fn sidebar(&self, _: &objc2_app_kit::NSToolbarItem) {
            active(|shell| shell.settings.toggle_sidebar(&shell.model.borrow(), self));
        }
        #[unsafe(method(codeRimSection:))]
        fn section(&self, item:&NSMenuItem) {
            if let Some(section) = Section::ALL.get(item.tag() as usize) {
                active(|shell| shell.open(*section));
            }
        }
        #[unsafe(method(codeRimMenu:))]
        fn menu(&self, sender: &NSMenuItem) {
            if let Some(action) = menu::action(sender.tag()) {
                active(|shell| {
                    if matches!(action,DesktopAction::OpenSection(_) | DesktopAction::Refresh)
                        && shell.settings.get().is_some_and(|s|s.window.attachedSheet().is_some()) {
                        return;
                    }
                    shell.dispatch(action);
                });
            } else if sender.tag()==menu::PRIVACY {
                active(|shell|{
                    let enabled=!shell.model.borrow().privacy;
                    shell.dispatch(DesktopAction::SetPrivacy(enabled));
                });
            } else if sender.tag() == menu::SETTINGS {
                active(Shell::show_settings);
            } else if sender.tag() == menu::AUTOMATIC_CHECKS {
                active(|shell| {
                    if let Some(current) = shell.menu.automatic.get() {
                        shell.update_checks(Some(!current));
                    }
                });
            } else {
                active(|shell| {
                    if shell.settings.get().is_none() || !shell.settings.window.isKeyWindow() || shell.settings.window.attachedSheet().is_some() {return;}
                    let action=menu::shortcut(&shell.model.borrow(),sender.tag());
                    if let Some(action)=action{shell.dispatch(action);}
                });
            }
        }

        #[unsafe(method(codeRimPickerSearch:))]
        fn filter_picker(&self, sender: &NSSearchField) {
            active(|shell| {
                if let Some(picker)=shell.picker.borrow().as_ref() && *picker.search==*sender && !settings::composing(sender) {
                    picker.render();
                }
            });
        }
        #[unsafe(method(codeRimSearch:))]
        fn search(&self, sender: &NSSearchField) {
            active(|shell| {
                if *shell.settings.search==*sender && let Some(query)=shell.settings.submitted_search() {
                    shell.dispatch(DesktopAction::Search(query));
                }
            });
        }

        #[unsafe(method(codeRimFind:))]
        fn find(&self, _: &NSMenuItem) {
            active(|shell| {
                let picker=shell.picker.borrow().as_ref().map(|p|(p.panel.clone(),p.search.clone()));
                if let Some((panel,search))=picker {
                    if !settings::composing(&search) && panel.makeFirstResponder(Some(&search)) {
                        // SAFETY: This is the editable search field of the retained provider sheet.
                        unsafe { search.selectText(None); }
                    }
                } else { shell.settings.find(); }
            });
        }

        #[unsafe(method(codeRimWake:))]
        fn wake(&self, _: &NSNotification) {
            active(|shell| {
                shell.reposition();
                shell.dispatch(DesktopAction::Wake);
            });
        }

        #[unsafe(method(codeRimDisplays:))]
        fn displays(&self, note: &NSNotification) {
            active(|shell| {
                shell.reposition();
                // SAFETY: This is the immutable name registered in observe().
                if unsafe { &*note.name() == NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification }
                    && let Some(settings) = shell.settings.get()
                {
                    settings.motion_changed(&shell.model.borrow(), false);
                    if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
                        shell.stop_qr_motion();
                    }
                }
            });
        }

        #[unsafe(method(codeRimSuspendNotch:))]
        fn suspend_notch(&self, note: &NSNotification) {
            // SAFETY: These are the same immutable names used by observe().
            let session = unsafe { &*note.name() == objc2_app_kit::NSWorkspaceSessionDidResignActiveNotification };
            active(|shell| {
                shell.notch.sleep(session, true);
                shell.stop_qr_motion();
                if let Some(settings) = shell.settings.get() {
                    settings.motion_changed(&shell.model.borrow(), true);
                }
            });
        }

        #[unsafe(method(codeRimResumeNotch:))]
        fn resume_notch(&self, note: &NSNotification) {
            // SAFETY: These are the same immutable names used by observe().
            let session = unsafe { &*note.name() == objc2_app_kit::NSWorkspaceSessionDidBecomeActiveNotification };
            active(|shell| {
                shell.notch.sleep(session, false);
                if let Some(settings) = shell.settings.get() {
                    settings.motion_changed(&shell.model.borrow(), false);
                }
                shell.reposition();
            });
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        // SAFETY: NSObject init takes no parameters and initializes Self.
        unsafe { msg_send![Self::alloc(mtm), init] }
    }

    fn observe(&self) {
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: These AppKit workspace notifications are delivered on the
        // main thread. The matching one-argument selectors are above. Shell
        // retains this delegate until removeObserver runs during shutdown.
        unsafe {
            for name in [
                objc2_app_kit::NSWorkspaceScreensDidSleepNotification,
                objc2_app_kit::NSWorkspaceSessionDidResignActiveNotification,
            ] {
                center.addObserver_selector_name_object(
                    self,
                    sel!(codeRimSuspendNotch:),
                    Some(name),
                    None,
                );
            }
            for name in [
                objc2_app_kit::NSWorkspaceScreensDidWakeNotification,
                objc2_app_kit::NSWorkspaceSessionDidBecomeActiveNotification,
            ] {
                center.addObserver_selector_name_object(
                    self,
                    sel!(codeRimResumeNotch:),
                    Some(name),
                    None,
                );
            }
            center.addObserver_selector_name_object(
                self,
                sel!(codeRimWake:),
                Some(NSWorkspaceDidWakeNotification),
                None,
            );
            for name in [
                NSWorkspaceDidActivateApplicationNotification,
                NSWorkspaceActiveSpaceDidChangeNotification,
                NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
            ] {
                center.addObserver_selector_name_object(
                    self,
                    sel!(codeRimDisplays:),
                    Some(name),
                    None,
                );
            }
        }
    }
}

struct Shell {
    id: u64,
    app: Retained<NSApplication>,
    delegate: Retained<Delegate>,
    menu: menu::StatusMenu,
    settings: settings::DeferredSettings,
    account_window: settings::Accounts,
    notch: notch::Notch,
    model: RefCell<DesktopState>,
    events: Sender<DesktopAction>,
    notifications: Option<notifications::Hub>,
    last_notification: Cell<Option<u64>>,
    last_effect: Cell<Option<u64>>,
    // present_request consumes the payload. Retain only the serial until
    // the engine closes this QR, including expiration and remote approval.
    pairing_sheet: Cell<Option<u64>>,
    widgets: widgets::Refresh,
    panel: RefCell<Option<(u64, Retained<objc2_app_kit::NSOpenPanel>)>>,
    sheet: RefCell<Option<effects::Sheet>>,
    picker: RefCell<Option<settings::Picker>>,
    privacy_pending: Cell<bool>,
    closing: Cell<bool>,
    started: Cell<bool>,
    smoke: bool,
}

impl Shell {
    fn install(
        mtm: MainThreadMarker,
        initial: DesktopState,
        events: Sender<DesktopAction>,
        smoke: bool,
    ) -> Result<Rc<Self>, String> {
        if ACTIVE.with(|value| value.borrow().is_some()) {
            return Err("The CodeRim AppKit loop is already installed".into());
        }
        let app = NSApplication::sharedApplication(mtm);
        // LSUIElement launches the bundled app as an accessory already.
        // AppKit can return false when asked to repeat the current policy.
        if app.activationPolicy() != NSApplicationActivationPolicy::Accessory
            && !app.setActivationPolicy(NSApplicationActivationPolicy::Accessory)
        {
            return Err("Cannot use the macOS menu bar activation policy".into());
        }
        if NSScreen::screens(mtm).count() == 0 {
            return Err("A macOS desktop session is required".into());
        }
        let delegate = Delegate::new(mtm);
        let menu = menu::StatusMenu::new(mtm, &delegate, &initial)?;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let shell = Rc::new(Self {
            id,
            notifications: notifications::Hub::install(id, smoke, initial.task_banners),
            app,
            menu,
            settings: settings::DeferredSettings::new(&delegate, smoke),
            account_window: settings::Accounts::new(mtm, &delegate),
            notch: notch::Notch::new(mtm),
            delegate,
            model: RefCell::new(initial),
            events,
            last_notification: Cell::new(None),
            last_effect: Cell::new(None),
            pairing_sheet: Cell::new(None),
            widgets: widgets::Refresh::default(),
            panel: RefCell::new(None),
            sheet: RefCell::new(None),
            picker: RefCell::new(None),
            privacy_pending: Cell::new(false),
            closing: Cell::new(false),
            started: Cell::new(false),
            smoke,
        });
        ACTIVE.with(|value| *value.borrow_mut() = Some(shell.clone()));
        shell
            .app
            .setDelegate(Some(ProtocolObject::from_ref(&*shell.delegate)));
        Ok(shell)
    }

    fn start(&self) {
        if self.started.replace(true) {
            return;
        }
        self.delegate.observe();
        self.start_widgets();
        if !self.smoke {
            self.read_host_status();
        }
        self.reposition();
        self.present_request();
    }

    fn read_host_status(&self) {
        if self.smoke || !self.started.get() || self.closing.get() {
            return;
        }
        self.update_checks(None);
        if let Some(hub) = &self.notifications {
            hub.read_status();
        }
    }

    fn update_checks(&self, desired: Option<bool>) {
        let actual = if self.smoke {
            desired
        } else {
            services::automatic_checks(self.app.mtm(), desired)
        };
        self.menu
            .set_automatic(actual, &self.delegate, &self.model.borrow());
        if !self.smoke {
            self.publish_host_status();
        }
    }

    fn publish_host_status(&self) {
        let login = services::login_status(self.app.mtm());
        self.dispatch(DesktopAction::SystemStatus(
            coderim_presentation::focus::SystemStatus {
                login: login.map(|state| state == 1),
                needs_approval: login == Some(2),
                notifications: self
                    .notifications
                    .as_ref()
                    .map(|hub| hub.authorization.get())
                    .unwrap_or_default(),
                automatic_updates: self.menu.automatic.get(),
            },
        ));
    }

    fn reposition(&self) {
        if self.started.get() {
            self.notch.render(&self.model.borrow());
        }
    }

    fn open(&self, section: Section) {
        self.dispatch(DesktopAction::OpenSection(section));
    }

    // Reopening the existing window must not send an OpenSection action.
    // That action intentionally resets the search and selected provider.
    fn show_settings(&self) {
        if self.settings.scroll.documentView().is_none() {
            self.settings.render(&self.model.borrow(), true);
        }
        self.settings.present(&self.app, self.smoke);
    }

    fn dispatch(&self, action: DesktopAction) {
        match &action {
            DesktopAction::Command(id) if id == "notification-request" => {
                let model = self.model.borrow();
                if !self.smoke
                    && model.section == coderim_presentation::Section::Notch
                    && !model.reviewing
                    && (model.task_banners || model.alerts)
                    && let Some(hub) = &self.notifications
                {
                    hub.request_access();
                }
                return;
            }
            DesktopAction::Command(id) if id == "automatic-updates" => {
                if let Some(automatic) = self.menu.automatic.get() {
                    self.update_checks(Some(!automatic));
                }
                return;
            }
            DesktopAction::OpenAccounts(id)
                if self
                    .model
                    .borrow()
                    .accounts
                    .as_ref()
                    .is_some_and(|a| a.provider == *id) =>
            {
                self.account_window.present(&self.app, self.smoke);
                return;
            }
            DesktopAction::Command(id) if id == "provider-picker" => {
                self.open_picker();
                return;
            }
            DesktopAction::Command(id) if id == "close-picker" => {
                self.close_picker();
                return;
            }
            DesktopAction::Command(id)
                if (id.starts_with("picker-add/") || id.starts_with("picker-retry/"))
                    && self.picker_leaving() =>
            {
                // A detail activation is already in flight on the worker.
                return;
            }
            DesktopAction::Command(id) if id.starts_with("picker-add/") => {
                if !self.adding_provider(&id["picker-add/".len()..]) {
                    return;
                }
            }
            DesktopAction::SelectProvider(id) if !self.leave_picker(id) => return,
            DesktopAction::OpenSection(_)
            | DesktopAction::OpenWidget(_)
            | DesktopAction::SetPrivacy(false)
            | DesktopAction::OpenAccounts(_) => self.close_picker(),
            _ => {}
        }
        if let Some(settings) = self.settings.get()
            && (matches!(&action, DesktopAction::Command(k) if k == "usage/back")
                || matches!(&action,DesktopAction::Search(q) if q.is_empty() && settings.search.stringValue().length()>0))
        {
            settings.end_search();
        }
        if action == DesktopAction::Refresh
            && let Some(settings) = self.settings.get()
        {
            settings.refresh_feedback(&self.model.borrow());
        }
        if action == DesktopAction::Quit {
            self.stop();
            return;
        }
        if matches!(&action, DesktopAction::Command(key) if matches!(key.as_str(), "completion" | "completion-banners" | "sessions"))
            && self.model.borrow().task_banners
            && let Some(hub) = &self.notifications
        {
            // A pending permission reply may carry a title from the old settings.
            // A new task revision re-enables allowed banners after titles are cleared.
            hub.allow_tasks(false);
        }
        if let DesktopAction::SetPrivacy(enabled) = action {
            self.privacy_pending.set(enabled);
            if enabled {
                self.cancel_sheet();
                // Remove potentially sensitive text immediately while waiting
                // for the worker's privacy-filtered view, including tooltips.
                let scrubbed = DesktopState {
                    privacy: true,
                    rows: Vec::new(),
                    added_providers: None,
                    provider_choices: Vec::new(),
                    rings: Vec::new(),
                    chart: None,
                    usage: None,
                    accounts: None,
                    form: Default::default(),
                    activity: Vec::new(),
                    request: None,
                    expand_serial: None,
                    search: String::new(),
                    status: String::new(),
                    notification: None,
                    ..self.model.borrow().clone()
                };
                self.update(scrubbed);
            }
        }
        if matches!(
            action,
            DesktopAction::OpenSection(_)
                | DesktopAction::SelectProvider(_)
                | DesktopAction::OpenWidget(_)
        ) {
            if let Some(settings) = self.settings.get() {
                settings.end_search();
            }
            self.show_settings();
        }
        if self.events.send(action).is_err() {
            self.stop();
        }
    }

    fn apply(&self, next: DesktopState) {
        if self.privacy_pending.get() {
            if !next.privacy {
                // A frame queued before the privacy toggle still contains
                // unfiltered text. Wait until the engine acknowledges it.
                return;
            }
            self.privacy_pending.set(false);
        }
        // The smoke driver sends hundreds of frames synchronously, without
        // the event loop that normally drains AppKit's temporary objects.
        if self.smoke {
            autoreleasepool(|_| self.update(next));
        } else {
            self.update(next);
        }
    }

    fn update(&self, next: DesktopState) {
        let previous = self.model.replace(next);
        let model = self.model.borrow();
        self.menu.update(&self.delegate, &model);
        if previous != *model {
            if let Some(settings) = self.settings.get() {
                let reset = settings.transition(&previous, &model);
                if reset
                    || settings::needs_update(&previous, &model)
                    || (previous.status != model.status && !settings.patch_status(&model.status))
                {
                    settings.render(&model, reset);
                    settings.reveal_selection(&previous, &model);
                }
                settings.animation(&previous, &model);
            }
            self.notch.render(&model);
        }
        // The same validation error can occur twice. Release the pending
        // sheet action even if its result has exactly the previous wording.
        if self.settings.get().is_some() {
            self.sync_picker(&previous, &model);
        }
        self.update_widgets(&previous, &model);
        if let Some(hub) = &self.notifications {
            let retired = previous.task_revision != model.task_revision;
            let task_opt_out = previous.task_banners && !model.task_banners;
            if retired {
                hub.allow_tasks(false);
            }
            if retired || previous.task_banners != model.task_banners {
                hub.allow_tasks(model.task_banners);
            }
            if previous.privacy != model.privacy
                || (previous.notification.is_some()
                    && model.notification.is_none()
                    && !task_opt_out
                    && !retired)
            {
                hub.invalidate(model.privacy);
            }
        }
        if let Some(note) = &model.notification
            && self
                .last_notification
                .get()
                .is_none_or(|old| note.serial > old)
        {
            self.last_notification.set(Some(note.serial));
            if let Some(hub) = &self.notifications {
                hub.deliver(note.clone());
            }
        }
        let became_private = model.privacy && !previous.privacy;
        if model.reduce_motion || became_private {
            self.stop_qr_motion();
        }
        let qr_closed = self.pairing_sheet.get().is_some_and(|serial| {
            model
                .request
                .as_ref()
                .is_none_or(|request| request.serial != serial)
        });
        if qr_closed {
            self.pairing_sheet.take();
        }
        let close_accounts = previous.accounts.is_some() && model.accounts.is_none();
        if previous.accounts != model.accounts
            || (model.accounts.is_some()
                && (previous.status != model.status || previous.ko != model.ko))
        {
            let opening = previous.accounts.as_ref().map(|a| &a.provider)
                != model.accounts.as_ref().map(|a| &a.provider);
            let changed = previous.accounts.as_ref().map(|a| a.reviewing)
                != model.accounts.as_ref().map(|a| a.reviewing);
            self.account_window.render(&model, opening || changed);
            if opening && model.accounts.is_some() {
                self.account_window.present(&self.app, self.smoke);
            }
        }
        drop(model);
        if became_private || close_accounts || self.expired_sheet() {
            self.cancel_sheet();
        }
        if qr_closed && !became_private && self.model.borrow().request.is_none() {
            self.restore_pairing_focus();
        }
        if close_accounts
            && !became_private
            && let Some(panel) = &previous.accounts
            && let Some(settings) = self.settings.get()
            && let Some(page) = settings.scroll.documentView()
            && let Some(button) = page
                .subviews()
                .iter()
                .filter_map(|v| v.downcast::<button::Button>().ok())
                .find(|b| b.sends(&DesktopAction::OpenAccounts(panel.provider.clone())))
        {
            settings.window.makeFirstResponder(Some(&button));
        }
        self.present_request();
    }

    fn present_request(&self) {
        let request = self.model.borrow_mut().request.take();
        if let Some(request) = request {
            let ko = self.model.borrow().ko;
            self.request(request, ko);
        }
    }

    fn shutdown(&self) {
        if self.closing.replace(true) {
            return;
        }
        self.close_picker();
        self.cancel_sheet();
        let _ = self.events.send(DesktopAction::Quit);
        // SAFETY: The same retained delegate is still alive when unregistered.
        unsafe {
            NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .removeObserver(&self.delegate)
        };
        self.notch.hide();
        self.account_window.close();
        if let Some(settings) = self.settings.get() {
            settings.motion_changed(&self.model.borrow(), true);
            settings.close();
        }
        self.menu.remove();
        if let Some(hub) = &self.notifications {
            hub.detach();
        }
        self.app.setDelegate(None);
        ACTIVE.with(|value| *value.borrow_mut() = None);
    }

    fn stop(&self) {
        self.shutdown();
        self.app.stop(None);
        // stop() is observed at the next event boundary. An app-defined event
        // also wakes the event loop if the engine stopped on a worker thread.
        if let Some(event) = NSEvent::otherEventWithType_location_modifierFlags_timestamp_windowNumber_context_subtype_data1_data2(
            NSEventType::ApplicationDefined, NSPoint::ZERO, NSEventModifierFlags::empty(),
            0., 0, None, 0, 0, 0,
        ) {
            self.app.postEvent_atStart(&event, false);
        }
    }
}

/// Start the macOS application. Call on the main thread and keep the worker's
/// state sender alive until Quit. Dropping that sender stops the UI gracefully.
pub fn run(
    initial: DesktopState,
    events: Sender<DesktopAction>,
    updates: Receiver<DesktopState>,
) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("The macOS UI must run on the main thread")?;
    autoreleasepool(|_| {
        let shell = Shell::install(mtm, initial, events, false)?;
        let id = shell.id;
        let mut visible = shell.model.borrow().visible;
        let closed = Arc::new(AtomicBool::new(false));
        let worker_closed = closed.clone();
        let bridge = std::thread::Builder::new()
            .name("coderim-appkit".into())
            .spawn(move || {
                // Reuse the bridge's bounded shutdown wait. Dock edits and
                // switching windows inside one app can change visibleFrame
                // without a workspace notification. Never wake the engine,
                // poll a hidden panel, or queue a backlog while AppKit is busy.
                let interval = Duration::from_secs(1);
                let mut checked = Instant::now();
                let pending = Arc::new(AtomicBool::new(false));
                while !worker_closed.load(Ordering::Acquire) {
                    match updates.recv_timeout(interval) {
                        Ok(state) => {
                            visible = state.visible;
                            enqueue(id, move |shell| shell.apply(state));
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            enqueue(id, Shell::stop);
                            break;
                        }
                    }
                    if visible
                        && checked.elapsed() >= interval
                        && !pending.swap(true, Ordering::AcqRel)
                    {
                        checked = Instant::now();
                        let completed = pending.clone();
                        enqueue(id, move |shell| {
                            shell.notch.follow_display(&shell.model.borrow());
                            completed.store(false, Ordering::Release);
                        });
                    }
                }
            })
            .map_err(|err| {
                shell.shutdown();
                err.to_string()
            })?;
        shell.app.run();
        shell.shutdown();
        closed.store(true, Ordering::Release);
        bridge
            .join()
            .map_err(|_| "macOS UI bridge terminated unexpectedly".to_string())
    })
}
