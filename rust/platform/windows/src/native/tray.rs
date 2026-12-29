//! Explorer icon and keyboard-accessible popup. A process-local HWND/ID pair
//! keeps preview and installed icons independent, including after Explorer restarts.
use super::{TRAY_MESSAGE, failure, graphics::Icon};
use crate::{
    model::{text, wide, write_wide},
    notifications::{Queue, Sound},
};
use coderim_presentation::{DesktopAction, DesktopState, Edge, Section, Size};
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::{HWND, POINT},
    System::Diagnostics::Debug::MessageBeep,
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

const TRAY_ID: u32 = 1;
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

pub(super) enum TrayEvent {
    Popup(POINT),
    Open,
    Shown,
    Dismissed,
}

pub(super) fn decode(wparam: usize, lparam: isize) -> Option<TrayEvent> {
    // NOTIFYICON_VERSION_4 packs the icon ID and event in LPARAM, and the
    // signed screen-space anchor in WPARAM. The anchor supports keyboard use.
    if (lparam as u32 >> 16) != TRAY_ID {
        return None;
    }
    match lparam as u32 & 0xffff {
        NIN_SELECT | NIN_KEYSELECT | WM_CONTEXTMENU => Some(TrayEvent::Popup(POINT {
            x: wparam as i16 as i32,
            y: (wparam >> 16) as i16 as i32,
        })),
        NIN_BALLOONUSERCLICK => Some(TrayEvent::Open),
        NIN_BALLOONSHOW => Some(TrayEvent::Shown),
        NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => Some(TrayEvent::Dismissed),
        _ => None,
    }
}

pub(super) struct Tray {
    owner: HWND,
    icon: Icon,
    installed: bool,
    pub queue: Queue,
}

impl Tray {
    pub fn new(owner: HWND) -> Result<Self, String> {
        // SAFETY: The owner is the already-created dashboard window.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(owner)) };
        let mut tray = Self {
            owner,
            icon: Icon::load(size.max(16) as u32)?,
            installed: false,
            queue: Queue::default(),
        };
        tray.install()?;
        Ok(tray)
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.owner,
            uID: TRAY_ID,
            ..Default::default()
        }
    }

    pub fn install(&mut self) -> Result<(), String> {
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = TRAY_MESSAGE;
        data.hIcon = self.icon.0;
        write_wide(&mut data.szTip, "CodeRim · Rust");
        // SAFETY: Explorer copies the structure. The icon and window outlive registration.
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                let add = failure("Shell_NotifyIconW(NIM_ADD)");
                if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                    let modify = failure("Shell_NotifyIconW(NIM_MODIFY)");
                    return Err(format!("{add}, {modify}"));
                }
            }
            self.installed = true;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if Shell_NotifyIconW(NIM_SETVERSION, &data) == 0 {
                return Err(failure("Shell_NotifyIconW(NIM_SETVERSION)"));
            }
        }
        Ok(())
    }

    pub fn send_next(&mut self) -> Result<bool, String> {
        let Some(balloon) = self.queue.reserve() else {
            return Ok(false);
        };
        let mut data = self.data();
        data.uFlags = NIF_INFO | NIF_REALTIME;
        data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        if balloon.sound != Sound::Shell {
            data.dwInfoFlags |= NIIF_NOSOUND;
        }
        write_wide(&mut data.szInfoTitle, &balloon.title);
        write_wide(&mut data.szInfo, &balloon.body);
        // SAFETY: Explorer copies both bounded, terminated text buffers.
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) } == 0 {
            self.queue.clear();
            return Err(failure("Shell_NotifyIconW(NIF_INFO)"));
        }
        Ok(true)
    }

    pub fn shown(&mut self) {
        // Match Windows' original Finished and Blocked sound aliases. Only
        // play after Explorer confirms display. Shell audio is disabled for
        // these balloons so one notification never produces two sounds.
        let alias = match self.queue.shown() {
            Sound::NeedsInput => MB_ICONEXCLAMATION,
            Sound::Finished => MB_ICONASTERISK,
            Sound::Silent | Sound::Shell => return,
        };
        // SAFETY: This asynchronous system alias needs no caller-owned buffer.
        unsafe {
            MessageBeep(alias);
        }
    }

    pub fn clear(&mut self) {
        if self.queue.clear() && self.installed {
            let mut data = self.data();
            data.uFlags = NIF_INFO;
            // SAFETY: An empty info buffer withdraws the current balloon.
            unsafe {
                Shell_NotifyIconW(NIM_MODIFY, &data);
            }
        }
    }

    pub fn menu(
        &self,
        state: &DesktopState,
        point: POINT,
    ) -> Result<Option<DesktopAction>, String> {
        let menu = Menu::new()?;
        let mut actions = Vec::new();
        let ko = state.ko;
        let mut add = |menu: &Menu, title: &str, selected: bool, action: DesktopAction| {
            actions.push(action);
            menu.append(
                if selected { MF_CHECKED } else { MF_STRING },
                actions.len(),
                title,
            )
        };
        add(
            &menu,
            text(ko, "Token &Usage…\tCtrl+U", "사용량(&U)…\tCtrl+U"),
            false,
            DesktopAction::OpenSection(Section::Usage),
        )?;
        add(
            &menu,
            text(ko, "&Refresh\tF5", "새로고침(&R)\tF5"),
            false,
            DesktopAction::Refresh,
        )?;
        menu.separator()?;
        add(
            &menu,
            text(ko, "Show &notch", "노치 표시(&N)"),
            state.visible,
            DesktopAction::ToggleVisible,
        )?;
        add(
            &menu,
            text(ko, "Expand on &hover", "포인터 접근 시 펼치기(&H)"),
            state.hover,
            DesktopAction::ToggleHover,
        )?;
        if !state.privacy {
            let accounts = state
                .rings
                .iter()
                .filter(|r| matches!(r.id.as_str(), "codex" | "claude"));
            let mut submenu = None;
            for ring in accounts {
                if submenu.is_none() {
                    submenu = Some(Menu::new()?);
                }
                if let Some(accounts) = &submenu {
                    add(
                        accounts,
                        &ring.label.replace('&', "&&"),
                        false,
                        DesktopAction::OpenAccounts(ring.id.clone()),
                    )?;
                }
            }
            if let Some(accounts) = submenu {
                menu.submenu(accounts, text(ko, "Manage acc&ounts", "계정 관리(&O)"))?;
            }
        }
        let positions = Menu::new()?;
        for (edge, label) in [
            (Edge::Left, text(ko, "Left", "왼쪽")),
            (Edge::Right, text(ko, "Right", "오른쪽")),
            (Edge::Top, text(ko, "Top", "위")),
            (Edge::Bottom, text(ko, "Bottom", "아래")),
        ] {
            add(
                &positions,
                label,
                state.edge == edge,
                DesktopAction::SetEdge(edge),
            )?;
        }
        positions.separator()?;
        add(
            &positions,
            text(ko, "Recenter", "중앙 정렬"),
            false,
            DesktopAction::SetOffset(0.0),
        )?;
        menu.submenu(positions, text(ko, "Screen &edge", "화면 가장자리(&E)"))?;
        let sizes = Menu::new()?;
        for (size, label) in [
            (Size::Small, text(ko, "Small", "작게")),
            (Size::Medium, text(ko, "Medium", "보통")),
            (Size::Large, text(ko, "Large", "크게")),
        ] {
            add(
                &sizes,
                label,
                state.size == size,
                DesktopAction::SetSize(size),
            )?;
        }
        menu.submenu(sizes, text(ko, "Si&ze", "크기(&Z)"))?;
        add(
            &menu,
            text(ko, "Limit &alerts", "한도 알림(&A)"),
            state.alerts,
            DesktopAction::ToggleAlerts,
        )?;
        add(
            &menu,
            text(ko, "Screen sharing &mode", "화면 공유 모드(&M)"),
            state.privacy,
            DesktopAction::SetPrivacy(!state.privacy),
        )?;
        menu.separator()?;
        add(
            &menu,
            text(ko, "&Providers…", "제공업체(&P)…"),
            false,
            DesktopAction::OpenSection(Section::Providers),
        )?;
        add(
            &menu,
            text(ko, "&Settings…\tCtrl+,", "설정(&S)…\tCtrl+,"),
            false,
            DesktopAction::OpenSection(Section::General),
        )?;
        add(
            &menu,
            text(ko, "&Check for updates…", "업데이트 확인(&C)…"),
            false,
            DesktopAction::CheckUpdates,
        )?;
        menu.separator()?;
        add(
            &menu,
            text(ko, "&Quit CodeRim\tCtrl+Q", "CodeRim 종료(&Q)\tCtrl+Q"),
            false,
            DesktopAction::Quit,
        )?;
        // SAFETY: TrackPopupMenu is synchronous. The dashboard remains a live menu
        // owner even when hidden. Only an explicit menu invocation can request
        // foreground activation, never the edge panel.
        let selected = unsafe {
            SetForegroundWindow(self.owner);
            let result = TrackPopupMenu(
                menu.0,
                TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
                point.x,
                point.y,
                0,
                self.owner,
                null(),
            );
            PostMessageW(self.owner, WM_NULL, 0, 0);
            if result == 0 {
                Shell_NotifyIconW(NIM_SETFOCUS, &self.data());
            }
            result
        };
        Ok((selected > 0)
            .then(|| actions.get(selected as usize - 1).cloned())
            .flatten())
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if self.installed {
            // SAFETY: Identifier belongs to this tray, and is still valid here.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
        }
    }
}

struct Menu(HMENU);
impl Menu {
    fn new() -> Result<Self, String> {
        // SAFETY: The returned handle has exactly one owner.
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            Err(failure("CreatePopupMenu"))
        } else {
            Ok(Self(menu))
        }
    }

    fn append(&self, flags: MENU_ITEM_FLAGS, id: usize, label: &str) -> Result<(), String> {
        // SAFETY: All menu strings are copied; no user-controlled pointer or ID.
        if unsafe { AppendMenuW(self.0, flags, id, wide(label).as_ptr()) } == 0 {
            return Err(failure("AppendMenuW"));
        }
        Ok(())
    }

    fn submenu(&self, child: Self, title: &str) -> Result<(), String> {
        self.append(MF_POPUP, child.0 as usize, title)?;
        // The parent menu now owns and destroys this submenu.
        std::mem::forget(child);
        Ok(())
    }

    fn separator(&self) -> Result<(), String> {
        self.append(MF_SEPARATOR, 0, "")
    }
}
impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: This handle is not attached to a parent or in a menu loop.
        unsafe { DestroyMenu(self.0) };
    }
}
