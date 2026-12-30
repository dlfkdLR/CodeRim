use block2::RcBlock;
use coderim_presentation::{DesktopAction, DesktopState, Section, focus::UpdateMode};
use objc2::rc::Retained;
use objc2::runtime::{Bool, Sel};
use objc2::{MainThreadOnly, sel};
use objc2_app_kit::{
    NSAccessibility, NSApplication, NSBezierPath, NSColor, NSImage, NSMenu, NSMenuItem,
    NSSquareStatusItemLength, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString, ns_string};

use super::{Delegate, Shell, localized, settings};

pub(super) const USAGE: isize = 1;
pub(super) const SETTINGS: isize = 2;
const VISIBILITY: isize = 3;
pub(super) const REFRESH: isize = 4;
pub(super) const UPDATES: isize = 5;
pub(super) const QUIT: isize = 6;
pub(super) const PROVIDERS: isize = 7;
pub(super) const AUTOMATIC_CHECKS: isize = 8;
pub(super) const AUTOMATIC_INSTALL: isize = 9;
const NAV_START: isize = 30;
const SHORTCUTS: [(&str, &str, &str, &str, bool); 6] = [
    ("usage/overview", "개요", "Overview", "1", false),
    ("usage/analytics", "분석", "Analytics", "2", false),
    ("usage/limits", "한도", "Limits", "3", false),
    ("usage/back", "뒤로", "Back", "[", false),
    ("source/codex", "Codex", "Codex", "1", true),
    ("source/claude", "Claude", "Claude", "2", true),
];

fn enabled(model: &DesktopState) -> [bool; 6] {
    SHORTCUTS.map(|(command, ..)| {
        if command == "usage/back" {
            return model.settings_back().is_some();
        }
        model.section == Section::Usage
            && !model.reviewing
            && model
                .usage
                .as_ref()
                .is_some_and(|page| page.supports(command))
    })
}

fn shortcut(model: &DesktopState, tag: isize) -> Option<DesktopAction> {
    let index = tag.checked_sub(NAV_START)? as usize;
    let command = SHORTCUTS.get(index)?.0;
    if command == "usage/back" {
        return model.settings_back();
    }
    enabled(model)[index].then(|| DesktopAction::Command(command.to_owned()))
}

// Inline confirmations do not install an AppKit sheet. Their pending action
// must survive an unrelated refresh, including a retained menu command.
pub(super) fn can_refresh(model: &DesktopState) -> bool {
    !model.reviewing
        && !model.accounts.as_ref().is_some_and(|panel| {
            panel.reviewing && panel.rows.iter().any(|row| {
            matches!(&row.action, Some(DesktopAction::Command(id)) if id == "confirm")
        })
        })
}

fn navigation_menu(delegate: &Delegate, ko: bool, available: [bool; 6]) -> Retained<NSMenu> {
    use objc2_app_kit::NSEventModifierFlags as Modifiers;
    let mtm = delegate.mtm();
    let menu = NSMenu::initWithTitle(
        NSMenu::alloc(mtm),
        &NSString::from_str(localized(ko, "이동", "Go")),
    );
    for (i, (_, kr, en, key, shift)) in SHORTCUTS.iter().copied().enumerate() {
        if !available[i] {
            continue;
        }
        let entry = item(mtm, localized(ko, kr, en), key, Some(sel!(codeRimMenu:)));
        entry.setTag(NAV_START + i as isize);
        entry.setKeyEquivalentModifierMask(if shift {
            Modifiers::Command | Modifiers::Shift
        } else {
            Modifiers::Command
        });
        // SAFETY: The main menu is detached before its delegate is released.
        unsafe {
            entry.setTarget(Some(delegate));
        }
        menu.addItem(&entry);
    }
    menu
}

#[test]
fn refresh_respects_inline_confirmations_without_blocking_read_only_account_views() {
    let mut model = DesktopState::default();
    assert!(can_refresh(&model));
    model.reviewing = true;
    assert!(!can_refresh(&model));
    model.reviewing = false;
    model.accounts = Some(coderim_presentation::AccountPanel {
        monitored: None,
        provider: "codex".into(),
        signing_in: false,
        busy: false,
        reviewing: true,
        local: None,
        rows: vec![coderim_presentation::Row {
            title: "목록에서 제거".into(),
            detail: String::new(),
            action: Some(DesktopAction::Command("confirm".into())),
        }],
    });
    assert!(!can_refresh(&model));
    model.accounts.as_mut().unwrap().rows[0].action =
        Some(DesktopAction::Command("account-cancel".into()));
    assert!(can_refresh(&model));
}

#[derive(Copy, Clone, PartialEq)]
struct Key {
    visible: bool,
    ko: bool,
    searchable: bool,
    shortcuts: [bool; 6],
}

pub(super) enum Command {
    Send(DesktopAction),
    Settings,
    ToggleUpdates(bool),
}

impl Shell {
    fn presenting_request(&self) -> bool {
        self.sheet.borrow().is_some() || self.panel.borrow().is_some()
    }

    // A sheet can belong to either window. Check the live host without
    // creating the deferred settings window just to validate its menu.
    pub(super) fn can_navigate(&self) -> bool {
        !self.presenting_request()
            && self.account_window.window.attachedSheet().is_none()
            && self.settings.get().is_none_or(|s| {
                s.window.attachedSheet().is_none() && !settings::composing(&s.search)
            })
    }

    pub(super) fn can_find(&self) -> bool {
        let Some(settings) = self.settings.get() else {
            return false;
        };
        let accounts = &self.account_window.window;
        if self.presenting_request()
            || !settings.window.isVisible()
            || accounts.isKeyWindow()
            || accounts.attachedSheet().is_some()
        {
            return false;
        }
        if let Some(sheet) = settings.window.attachedSheet() {
            return self
                .picker
                .try_borrow()
                .is_ok_and(|picker| picker.as_ref().is_some_and(|p| p.panel == sheet));
        }
        !settings.search.isHidden()
    }

    // AppKit validates before displaying a menu. Resolve again on delivery
    // because key equivalents and retained items can outlive that validation.
    pub(super) fn menu_command(&self, tag: isize) -> Option<Command> {
        Some(match tag {
            SETTINGS => Command::Settings,
            QUIT => Command::Send(DesktopAction::Quit),
            VISIBILITY if !self.presenting_request() => Command::Send(DesktopAction::ToggleVisible),
            AUTOMATIC_CHECKS | AUTOMATIC_INSTALL => {
                self.menu.automatic.get()?;
                Command::ToggleUpdates(tag == AUTOMATIC_INSTALL)
            }
            _ if !self.can_navigate() => return None,
            // An update check may replace the active input or pairing sheet.
            UPDATES => Command::Send(DesktopAction::CheckUpdates),
            USAGE => Command::Send(DesktopAction::OpenSection(Section::Usage)),
            PROVIDERS => Command::Send(DesktopAction::OpenSection(Section::Providers)),
            REFRESH if can_refresh(&self.model.borrow()) => Command::Send(DesktopAction::Refresh),
            REFRESH => return None,
            _ if self.settings.get()?.window.isKeyWindow() => {
                Command::Send(shortcut(&self.model.borrow(), tag)?)
            }
            _ => return None,
        })
    }
}

pub(super) fn mark() -> Retained<NSImage> {
    // Same vector geometry as CodeRimMark.swift. Template rendering lets
    // macOS choose foreground contrast, including the highlighted state.
    let draw = RcBlock::new(|rect: NSRect| {
        let center = NSPoint::new(
            rect.origin.x + rect.size.width * 0.5,
            rect.origin.y + rect.size.height * 0.5,
        );
        let diameter = rect.size.width.min(rect.size.height) * 16. / 18.;
        let path = NSBezierPath::bezierPath();
        for (start, end) in [(45_f64, 315_f64), (-24., 24.)] {
            let angle = start.to_radians();
            let radius = diameter * 0.5;
            path.moveToPoint(NSPoint::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            ));
            path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                center, radius, start, end, false,
            );
            path.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                center,
                diameter * 0.34,
                end,
                start,
                true,
            );
            path.closePath();
        }
        NSColor::blackColor().setFill();
        path.fill();
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(18., 18.), false, &draw);
    image.setTemplate(true);
    image
}

fn item(
    mtm: MainThreadMarker,
    title: &str,
    key: &str,
    selector: Option<Sel>,
) -> Retained<NSMenuItem> {
    // SAFETY: All selectors have one sender argument. The responder chain
    // handles editing commands, and Delegate handles codeRimMenu:.
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            selector,
            &NSString::from_str(key),
        )
    }
}

fn build(
    delegate: &Delegate,
    visible: bool,
    ko: bool,
    automatic: Option<UpdateMode>,
    reminder: bool,
) -> Retained<NSMenu> {
    let mtm = delegate.mtm();
    let menu = NSMenu::new(mtm);
    let toggle = if visible {
        localized(ko, "노치 숨기기", "Hide Notch")
    } else {
        localized(ko, "노치 표시", "Show Notch")
    };
    for (tag, title, key) in [
        (USAGE, localized(ko, "사용량 보기…", "Usage…"), "u"),
        (VISIBILITY, toggle, ""),
        (REFRESH, localized(ko, "모두 새로고침", "Refresh All"), "r"),
        (PROVIDERS, localized(ko, "제공업체…", "Providers…"), ""),
        (SETTINGS, localized(ko, "설정…", "Settings…"), ","),
        (
            UPDATES,
            if reminder {
                localized(ko, "새 업데이트 보기…", "View Available Update…")
            } else {
                localized(ko, "업데이트 확인…", "Check for Updates…")
            },
            "",
        ),
        (
            AUTOMATIC_CHECKS,
            localized(ko, "업데이트 자동 확인", "Check for Updates Automatically"),
            "",
        ),
        (
            AUTOMATIC_INSTALL,
            localized(
                ko,
                "자동 다운로드 및 설치",
                "Download and Install Automatically",
            ),
            "",
        ),
        (QUIT, localized(ko, "CodeRim 종료", "Quit CodeRim"), "q"),
    ] {
        if tag == PROVIDERS || tag == QUIT {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        let entry = item(mtm, title, key, Some(sel!(codeRimMenu:)));
        entry.setTag(tag);
        if matches!(tag, AUTOMATIC_CHECKS | AUTOMATIC_INSTALL) {
            let Some(mode) = automatic else { continue };
            entry.setState(isize::from(if tag == AUTOMATIC_CHECKS {
                mode.checks()
            } else {
                mode.installs()
            }));
        }
        // SAFETY: Shell owns Delegate until the menus have been detached.
        unsafe { entry.setTarget(Some(delegate)) };
        menu.addItem(&entry);
    }
    menu
}

fn editing_menu(delegate: &Delegate, ko: bool, searchable: bool) -> Retained<NSMenu> {
    let mtm = delegate.mtm();
    let edit = NSMenu::initWithTitle(
        NSMenu::alloc(mtm),
        &NSString::from_str(localized(ko, "편집", "Edit")),
    );
    for (name, key, selector) in [
        (localized(ko, "실행 취소", "Undo"), "z", sel!(undo:)),
        (localized(ko, "다시 실행", "Redo"), "Z", sel!(redo:)),
        (localized(ko, "잘라내기", "Cut"), "x", sel!(cut:)),
        (localized(ko, "복사", "Copy"), "c", sel!(copy:)),
        (localized(ko, "붙여넣기", "Paste"), "v", sel!(paste:)),
        (
            localized(ko, "모두 선택", "Select All"),
            "a",
            sel!(selectAll:),
        ),
    ] {
        edit.addItem(&item(mtm, name, key, Some(selector)));
    }
    if searchable {
        let find = item(
            mtm,
            localized(ko, "검색", "Find"),
            "f",
            Some(sel!(codeRimFind:)),
        );
        // SAFETY: Delegate owns this selector and outlives the menu.
        unsafe { find.setTarget(Some(delegate)) };
        edit.addItem(&NSMenuItem::separatorItem(mtm));
        edit.addItem(&find);
    }
    edit
}

pub(super) struct StatusMenu {
    pub(super) item: Retained<NSStatusItem>,
    last: std::cell::Cell<Option<Key>>,
    reminder: std::cell::Cell<bool>,
    pub(super) automatic: std::cell::Cell<Option<UpdateMode>>,
}

impl StatusMenu {
    pub fn new(
        mtm: MainThreadMarker,
        delegate: &Delegate,
        model: &DesktopState,
    ) -> Result<Self, String> {
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(NSSquareStatusItemLength);
        let Some(button) = item.button(mtm) else {
            bar.removeStatusItem(&item);
            return Err("macOS did not provide a menu bar item".to_string());
        };
        button.setImage(Some(&mark()));
        button.setAccessibilityLabel(Some(ns_string!("CodeRim")));
        let result = Self {
            item,
            last: std::cell::Cell::new(None),
            reminder: std::cell::Cell::new(false),
            automatic: std::cell::Cell::new(None),
        };
        result.update(delegate, model);
        Ok(result)
    }

    pub(super) fn set_reminder(&self, show: bool, delegate: &Delegate, model: &DesktopState) {
        if self.reminder.replace(show) == show {
            return;
        }
        if let Some(button) = self.item.button(delegate.mtm()) {
            let image = if show {
                NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("arrow.down.circle.fill"),
                    None,
                )
                .unwrap_or_else(mark)
            } else {
                mark()
            };
            button.setImage(Some(&image));
        }
        self.last.set(None);
        self.update(delegate, model);
    }

    pub fn set_automatic(
        &self,
        enabled: Option<UpdateMode>,
        delegate: &Delegate,
        model: &DesktopState,
    ) {
        if self.automatic.replace(enabled) != enabled {
            self.last.set(None);
            self.update(delegate, model);
        }
    }

    pub fn update(&self, delegate: &Delegate, model: &DesktopState) {
        let mtm = delegate.mtm();
        if let Some(button) = self.item.button(mtm) {
            let title = if self.reminder.get() {
                localized(
                    model.ko,
                    "CodeRim 업데이트가 있습니다",
                    "CodeRim update available",
                )
            } else if model.status.is_empty() {
                "CodeRim"
            } else {
                &model.status
            };
            let title = NSString::from_str(title);
            button.setToolTip(Some(&title));
            button.setAccessibilityLabel(Some(if self.reminder.get() {
                &title
            } else {
                ns_string!("CodeRim")
            }));
        }
        let searchable = super::settings::searchable(model);
        let key = Key {
            visible: model.visible,
            ko: model.ko,
            searchable,
            shortcuts: enabled(model),
        };
        if self.last.replace(Some(key)) == Some(key) {
            return;
        }
        let create_menu = || {
            build(
                delegate,
                model.visible,
                model.ko,
                self.automatic.get(),
                self.reminder.get(),
            )
        };
        self.item.setMenu(Some(&create_menu()));
        let menu = NSMenu::new(mtm);
        let application = NSMenuItem::new(mtm);
        application.setSubmenu(Some(&create_menu()));
        let edit = NSMenuItem::new(mtm);
        edit.setSubmenu(Some(&editing_menu(delegate, model.ko, searchable)));
        menu.addItem(&application);
        menu.addItem(&edit);
        if key.shortcuts.contains(&true) {
            let entry = NSMenuItem::new(mtm);
            entry.setSubmenu(Some(&navigation_menu(delegate, model.ko, key.shortcuts)));
            menu.addItem(&entry);
        }
        NSApplication::sharedApplication(mtm).setMainMenu(Some(&menu));
    }

    pub fn remove(&self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
        self.item.setMenu(None);
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).setMainMenu(None);
        }
    }
}
