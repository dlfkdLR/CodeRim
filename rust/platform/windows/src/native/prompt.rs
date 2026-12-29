//! Modeless native dialogs let the engine revoke a prompt while the user is
//! typing or while a pairing code is open. No nested message pump is needed.
use super::{
    Class, Event, Icon, Monitor, Window,
    dashboard::{child, title},
    defer, failure,
    graphics::Object,
};
use crate::{
    actions::Matrix,
    model::{Area, scaled, text, wide},
};
use coderim_presentation::{Effect, Reply, Request};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{DataExchange::*, Memory::*, Ole::CF_UNICODETEXT},
        UI::{
            Controls::{EM_EMPTYUNDOBUFFER, EM_SETLIMITTEXT},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};
use zeroize::Zeroizing;

const DETAIL: usize = 501;
const ENTRY: usize = 502;
const ACCEPT: usize = 503;
const CANCEL: usize = 504;
const COPY: usize = 505;
thread_local! {
    static QR:RefCell<Option<Matrix>>=const { RefCell::new(None) };
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: Called only for WM_PAINT. All drawing happens between paired
    // calls and uses borrowed system brushes.
    unsafe {
        let dc = BeginPaint(hwnd, &mut ps);
        if dc.is_null() {
            return;
        }
        let mut bounds = RECT::default();
        GetClientRect(hwnd, &mut bounds);
        FillRect(dc, &bounds, GetSysColorBrush(COLOR_BTNFACE));
        QR.with(|code| {
            let source = code.borrow();
            let Some(matrix) = source.as_ref() else {
                return;
            };
            let dpi = GetDpiForWindow(hwnd);
            let width = matrix.width() as i32;
            let size = (bounds.bottom - scaled(126, dpi)).min(bounds.right - scaled(20, dpi));
            let module = size / width;
            if module <= 0 {
                return;
            }
            let side = width * module;
            let x = (bounds.right - side) / 2;
            let y = scaled(62, dpi) + (size - side) / 2;
            let bg = RECT {
                left: x,
                top: y,
                right: x + side,
                bottom: y + side,
            };
            FillRect(dc, &bg, GetStockObject(WHITE_BRUSH));
            for j in 0..width {
                for i in 0..width {
                    if !matrix.dark(i as usize, j as usize) {
                        continue;
                    }
                    let left = x + module * i;
                    let top = y + module * j;
                    let tile = RECT {
                        left,
                        top,
                        right: left + module,
                        bottom: top + module,
                    };
                    FillRect(dc, &tile, GetStockObject(BLACK_BRUSH));
                }
            }
        });
        EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let event = match msg {
        WM_CLOSE => Event::Prompt(hwnd, CANCEL),
        WM_COMMAND if (wp >> 16) == BN_CLICKED as usize => Event::Prompt(hwnd, wp & 0xffff),
        WM_PAINT => {
            paint(hwnd);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_DPICHANGED if lp != 0 => {
            // SAFETY: The supplied RECT is valid for this message only.
            Event::PromptResize(hwnd, super::area(unsafe { *(lp as *const RECT) }))
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    };
    defer(hwnd, event);
    0
}

pub(super) struct Prompt {
    pub window: Window,
    _class: Class,
    serial: u64,
    owner: HWND,
    detail: HWND,
    input: Option<HWND>,
    qr: Option<Zeroizing<String>>,
    accept: HWND,
    cancel: HWND,
    font: Object,
}

impl Prompt {
    pub fn show(owner: &Window, icon: &Icon, ko: bool, request: Request) -> Result<Self, String> {
        let (heading, detail, secret, payload) = match request.effect {
            Effect::Input {
                title,
                detail,
                secret,
            } => (title, detail, secret, None),
            Effect::ShowQr { title, payload } => (
                title,
                text(
                    ko,
                    "Scan with CodeRim on your phone. Keep this link private.",
                    "휴대전화의 CodeRim으로 스캔하세요. 이 링크를 공유하지 마세요.",
                )
                .to_owned(),
                true,
                Some(Zeroizing::new(payload)),
            ),
            _ => return Err("Unexpected native prompt".into()),
        };
        let qr = payload
            .as_ref()
            .map(|p| Matrix::new(p).ok_or("Pairing code cannot be rendered"))
            .transpose()?;
        let parent = owner.rect()?;
        let monitor = Monitor::at(POINT {
            x: parent.x + parent.width / 2,
            y: parent.y + parent.height / 2,
        })?;
        let width = scaled(468, monitor.dpi).min(monitor.work.width);
        let height =
            scaled(if qr.is_some() { 548 } else { 257 }, monitor.dpi).min(monitor.work.height);
        let bounds = Area {
            x: monitor.work.x + (monitor.work.width - width) / 2,
            y: monitor.work.y + (monitor.work.height - height) / 2,
            width,
            height,
        };
        let class = Class::register(
            w!("CodeRim.Rust.Preview.Prompt.1"),
            Some(procedure),
            icon,
            null_mut(),
        )?;
        let window = Window::new(
            &class,
            WS_EX_CONTROLPARENT | WS_EX_DLGMODALFRAME,
            WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
            bounds,
        )?;
        let hwnd = window.0;
        title(hwnd, &heading);
        // SAFETY: Both windows belong to the main UI thread. A password or QR
        // window uses the OS display capture exclusion before any content appears.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, owner.0 as isize);
            if secret && SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) == 0 {
                return Err(failure("SetWindowDisplayAffinity"));
            }
        }
        let explanation = child(hwnd, DETAIL, w!("STATIC"), 0)?;
        title(explanation, &detail.replace('&', "&&"));
        let input = if qr.is_none() {
            let style = if secret { ES_PASSWORD } else { 0 };
            let control = child(
                hwnd,
                ENTRY,
                w!("EDIT"),
                WS_TABSTOP | WS_BORDER | (ES_AUTOHSCROLL | style) as u32,
            )?;
            // SAFETY: Bound the input before setting focus.
            unsafe {
                SendMessageW(control, EM_SETLIMITTEXT, 16384, 0);
            }
            Some(control)
        } else {
            None
        };
        let accept = child(
            hwnd,
            if qr.is_some() { COPY } else { ACCEPT },
            w!("BUTTON"),
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        )?;
        let cancel = child(hwnd, CANCEL, w!("BUTTON"), WS_TABSTOP)?;
        title(
            accept,
            if qr.is_some() {
                text(ko, "Copy link", "링크 복사")
            } else {
                text(ko, "Continue", "계속")
            },
        );
        title(
            cancel,
            if qr.is_some() {
                text(ko, "Done", "완료")
            } else {
                text(ko, "Cancel", "취소")
            },
        );
        QR.with(|cell| *cell.borrow_mut() = qr);
        let mut prompt = Self {
            window,
            _class: class,
            serial: request.serial,
            owner: owner.0,
            detail: explanation,
            input,
            qr: payload,
            accept,
            cancel,
            font: Object(null_mut()),
        };
        prompt.layout(None);
        // SAFETY: Only the dashboard is disabled and Prompt::drop always restores it.
        unsafe {
            EnableWindow(owner.0, 0);
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            SetFocus(input.unwrap_or(cancel));
        }
        Ok(prompt)
    }

    pub fn layout(&mut self, area: Option<Area>) {
        let hwnd = self.window.0;
        let mut bounds = RECT::default();
        // SAFETY: The previous font remains live until every control receives the new one.
        unsafe {
            if let Some(b) = area {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    b.x,
                    b.y,
                    b.width,
                    b.height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            GetClientRect(hwnd, &mut bounds);
            let dpi = GetDpiForWindow(hwnd);
            let s = |n| scaled(n, dpi);
            let font = Object::font(s(15), FW_NORMAL);
            let place = |control: HWND, x, y, w, h| {
                SendMessageW(control, WM_SETFONT, font.handle() as usize, 1);
                SetWindowPos(
                    control,
                    null_mut(),
                    x,
                    y,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            };
            let w = bounds.right;
            let h = bounds.bottom;
            let heading = if self.input.is_some() { s(82) } else { s(48) };
            place(self.detail, s(16), s(12), w - s(32), heading);
            if let Some(control) = self.input {
                place(control, s(16), s(100), w - s(32), s(30));
            }
            place(self.cancel, w - s(250), h - s(48), s(108), s(32));
            place(self.accept, w - s(132), h - s(48), s(116), s(32));
            self.font = font;
            InvalidateRect(hwnd, null(), 1);
        }
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    pub fn command(&self, id: usize) -> Option<Reply> {
        match id {
            CANCEL | 2 if self.qr.is_some() => Some(Reply::Success),
            CANCEL | 2 => Some(Reply::Cancel),
            COPY => Some(if copy_link(self.window.0, self.qr.as_ref()?) {
                Reply::Success
            } else {
                Reply::Failed
            }),
            ACCEPT | 1 => {
                let input = self.input?;
                let mut units = Zeroizing::new(vec![0_u16; 16385]);
                // SAFETY: This is the password control in this process. No
                // secret is serialized into a title, message or diagnostic.
                let n = unsafe { GetWindowTextW(input, units.as_mut_ptr(), units.len() as i32) };
                if n <= 0 {
                    return None;
                }
                Some(
                    String::from_utf16(&units[..n as usize])
                        .map(Reply::Text)
                        .unwrap_or(Reply::Failed),
                )
            }
            _ => None,
        }
    }

    pub fn navigate(&self, message: &MSG) -> bool {
        // SAFETY: Only consume input messages for this prompt and its children.
        let hwnd = self.window.0;
        unsafe {
            if message.hwnd != hwnd && IsChild(hwnd, message.hwnd) == 0 {
                return false;
            }
            if message.message == WM_KEYDOWN {
                let focus = GetFocus();
                let action = match message.wParam as u16 {
                    VK_ESCAPE => Some(CANCEL),
                    VK_RETURN if focus == self.cancel => Some(CANCEL),
                    VK_RETURN if self.qr.is_some() => Some(COPY),
                    VK_RETURN => Some(ACCEPT),
                    _ => None,
                };
                if let Some(id) = action {
                    defer(hwnd, Event::Prompt(hwnd, id));
                    return true;
                }
            }
            IsDialogMessageW(hwnd, message) != 0
        }
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        QR.with(|cell| *cell.borrow_mut() = None);
        // SAFETY: Prompt is dropped before the dashboard and all child HWNDs.
        unsafe {
            if let Some(control) = self.input {
                SetWindowTextW(control, w!(""));
                SendMessageW(control, EM_EMPTYUNDOBUFFER, 0, 0);
            }
            EnableWindow(self.owner, 1);
            ShowWindow(self.window.0, SW_HIDE);
        }
    }
}

fn send_clipboard(format: u32, units: &[u16]) -> bool {
    let bytes = size_of_val(units);
    // SAFETY: The caller has opened the clipboard. Copy the terminated
    // buffer into a movable allocation and transfer ownership only on success.
    unsafe {
        let allocation = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if allocation.is_null() {
            return false;
        }
        let target = GlobalLock(allocation);
        if target.is_null() {
            GlobalFree(allocation);
            return false;
        }
        std::ptr::copy_nonoverlapping(units.as_ptr(), target.cast(), units.len());
        GlobalUnlock(allocation);
        if SetClipboardData(format, allocation).is_null() {
            GlobalFree(allocation);
            return false;
        }
    }
    true
}

fn copy_link(hwnd: HWND, value: &str) -> bool {
    let terminated = Zeroizing::new(wide(value));
    // SAFETY: User clicked Copy. Opt out of Windows clipboard history and
    // cloud sync before placing this short-lived pairing code on the clipboard.
    unsafe {
        let history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let upload = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        if history == 0 || upload == 0 || OpenClipboard(hwnd) == 0 {
            return false;
        }
        let ok = EmptyClipboard() != 0
            && send_clipboard(history, &[0, 0])
            && send_clipboard(upload, &[0, 0])
            && send_clipboard(CF_UNICODETEXT.into(), &terminated);
        CloseClipboard();
        ok
    }
}
