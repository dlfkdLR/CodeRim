//! Standard keyboard and screen-reader friendly Win32 controls. The view keeps
//! control handles only. Stable actions are looked up on the current state.
use super::{Window, chart::ChartView, failure, graphics::Object, window_text};
use crate::model::{Area, list_top, scaled, text, wide};
use coderim_presentation::{DesktopAction, DesktopState, Row, Section};
use std::{ops::Range, ptr::null_mut};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::{FW_NORMAL, FW_SEMIBOLD, InvalidateRect},
        UI::{
            Controls::{EM_SETCUEBANNER, EM_SETLIMITTEXT, EM_SETSEL},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const NAV: Range<usize> = 100..106;
const SEARCH: usize = 200;
const ROWS: usize = 201;
const APPLY: usize = 202;
const REFRESH: usize = 203;
const DETAIL: usize = 204;
const SEARCH_LABEL: usize = 205;
const HEADING: usize = 206;
const STATUS: usize = 207;

pub(super) struct Dashboard {
    // Parent owns child controls. Drop it before releasing fonts selected in them.
    pub window: Window,
    sections: Vec<HWND>,
    heading: HWND,
    status: HWND,
    search_label: HWND,
    search: HWND,
    show_search: bool,
    chart: ChartView,
    rows: HWND,
    detail: HWND,
    apply: HWND,
    refresh: HWND,
    dpi: u32,
    font: Object,
    large: Object,
}

pub(super) fn child(parent: HWND, id: usize, class: PCWSTR, extra: u32) -> Result<HWND, String> {
    // SAFETY: A child control takes an integer ID in the HMENU slot. All class
    // names are static, system-supplied controls. The parent owns successful creations.
    let control = unsafe {
        CreateWindowExW(
            0,
            class,
            w!(""),
            WS_CHILD | WS_VISIBLE | extra,
            0,
            0,
            1,
            1,
            parent,
            id as HMENU,
            super::instance(),
            std::ptr::null(),
        )
    };
    if control.is_null() {
        Err(failure("CreateWindowExW(control)"))
    } else {
        Ok(control)
    }
}

pub(super) fn title(control: HWND, value: &str) {
    // SAFETY: The window copies our terminated text before returning.
    unsafe {
        SetWindowTextW(control, wide(value).as_ptr());
    }
}

impl Dashboard {
    pub fn build(window: Window) -> Result<Self, String> {
        let hwnd = window.0;
        let mut sections = Vec::new();
        for id in NAV {
            let group = if id == NAV.start { WS_GROUP } else { 0 };
            sections.push(child(
                hwnd,
                id,
                w!("BUTTON"),
                (BS_RADIOBUTTON | BS_PUSHLIKE) as u32 | WS_TABSTOP | group,
            )?);
        }
        let heading = child(hwnd, HEADING, w!("STATIC"), WS_GROUP)?;
        let status = child(hwnd, STATUS, w!("STATIC"), 0)?;
        let search_label = child(hwnd, SEARCH_LABEL, w!("STATIC"), 0)?;
        let search = child(
            hwnd,
            SEARCH,
            w!("EDIT"),
            WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
        )?;
        let chart = ChartView::build(hwnd)?;
        let rows = child(
            hwnd,
            ROWS,
            w!("LISTBOX"),
            WS_TABSTOP
                | WS_BORDER
                | WS_HSCROLL
                | WS_VSCROLL
                | (LBS_HASSTRINGS | LBS_NOINTEGRALHEIGHT | LBS_NOTIFY) as u32,
        )?;
        let detail = child(
            hwnd,
            DETAIL,
            w!("EDIT"),
            WS_TABSTOP
                | WS_BORDER
                | WS_VSCROLL
                | (ES_READONLY | ES_MULTILINE | ES_AUTOVSCROLL) as u32,
        )?;
        let apply = child(
            hwnd,
            APPLY,
            w!("BUTTON"),
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
        )?;
        let refresh = child(hwnd, REFRESH, w!("BUTTON"), WS_TABSTOP)?;
        // SAFETY: The edit control accepts a number of UTF-16 code units.
        unsafe {
            SendMessageW(search, EM_SETLIMITTEXT, 1024, 0);
        }
        let mut result = Self {
            window,
            sections,
            heading,
            status,
            search_label,
            search,
            show_search: true,
            chart,
            rows,
            detail,
            apply,
            refresh,
            dpi: 0,
            font: Object(null_mut()),
            large: Object(null_mut()),
        };
        result.layout();
        Ok(result)
    }

    pub fn layout(&mut self) {
        let mut client = RECT::default();
        // SAFETY: Valid dashboard HWND and stack storage.
        let dpi = unsafe {
            if GetClientRect(self.window.0, &mut client) == 0 {
                return;
            }
            GetDpiForWindow(self.window.0).max(48)
        };
        let scale = |value| scaled(value, dpi);
        if dpi != self.dpi {
            self.dpi = dpi;
            let regular = Object::font(scale(15), FW_NORMAL);
            let large = Object::font(scale(23), FW_SEMIBOLD);
            for control in self.sections.iter().copied().chain([
                self.heading,
                self.status,
                self.search_label,
                self.search,
                self.rows,
                self.detail,
                self.apply,
                self.refresh,
            ]) {
                let font = if control == self.heading {
                    large.handle()
                } else {
                    regular.handle()
                };
                // SAFETY: The new fonts stay alive until all children receive
                // their replacements or are destroyed.
                unsafe {
                    SendMessageW(control, WM_SETFONT, font as usize, 1);
                }
            }
            self.font = regular;
            self.large = large;
        }
        let place = |hwnd, x, y, w: i32, h: i32| {
            // SAFETY: Only windows belonging to this dashboard are positioned.
            unsafe {
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    x,
                    y,
                    w.max(1),
                    h.max(1),
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        };
        let (width, height) = (client.right, client.bottom);
        let pad = scale(14);
        let gap = scale(8);
        let inner = width - 2 * pad;
        let button = scale(34);
        let nav_columns = if inner < scale(642) { 3 } else { 6 };
        let tab = (inner + gap) / nav_columns;
        for (i, &section) in self.sections.iter().enumerate() {
            let i = i as i32;
            place(
                section,
                pad + (i % nav_columns) * tab,
                pad + (i / nav_columns) * (button + gap),
                tab - gap,
                button,
            );
        }
        let header_y = pad + (6 / nav_columns) * (button + gap);
        place(self.heading, pad, header_y, inner / 2, button);
        place(
            self.status,
            pad + inner / 2,
            header_y + scale(6),
            inner / 2,
            scale(25),
        );
        let search_y = header_y + button + gap;
        let search_width = scale(78);
        place(
            self.search_label,
            pad,
            search_y + scale(5),
            search_width,
            scale(24),
        );
        place(
            self.search,
            pad + search_width,
            search_y,
            inner - search_width,
            scale(26),
        );
        let list_y = search_y + if self.show_search { button } else { 0 };
        let toolbar = height - pad - button;
        let body = (toolbar - list_y - 2 * gap).max(0);
        let chart_height = self.chart.layout(
            Area {
                x: pad,
                y: list_y,
                width: inner,
                height: body,
            },
            &self.font,
            dpi,
        );
        let list_y = list_y + chart_height;
        let body = body - chart_height;
        let notes = (body / 3).min(scale(116));
        place(self.rows, pad, list_y, inner, body - notes);
        place(self.detail, pad, list_y + body - notes + gap, inner, notes);
        let action_width = scale(148).min((inner - gap) / 2);
        place(
            self.apply,
            width - pad - action_width,
            toolbar,
            action_width,
            button,
        );
        place(self.refresh, pad, toolbar, action_width, button);
    }

    pub fn show(&self) {
        // SAFETY: Called only for an explicit open request, unlike a hover update.
        unsafe {
            let mode = if IsIconic(self.window.0) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindow(self.window.0, mode);
            SetForegroundWindow(self.window.0);
            SetFocus(self.rows);
        }
    }

    pub fn hide(&self) {
        // SAFETY: The window remains alive for future tray invocations.
        unsafe {
            ShowWindow(self.window.0, SW_HIDE);
        }
    }

    fn selection(&self) -> Option<usize> {
        // SAFETY: LB_GETCURSEL returns an integer, including LB_ERR on empty lists.
        usize::try_from(unsafe { SendMessageW(self.rows, LB_GETCURSEL, 0, 0) }).ok()
    }

    fn selected<'a>(&self, state: &'a DesktopState) -> Option<&'a Row> {
        state.rows.get(self.selection()?)
    }

    fn reveal(&self, index: usize, previous_top: usize) {
        // SAFETY: This is a fixed-height Win32 list box. Its child client area
        // already excludes scroll bars and borders at the current monitor DPI.
        unsafe {
            let mut client = RECT::default();
            let height = SendMessageW(self.rows, LB_GETITEMHEIGHT, 0, 0) as i32;
            if height > 0 && GetClientRect(self.rows, &mut client) != 0 {
                let page = (client.bottom / height).max(1) as usize;
                SendMessageW(
                    self.rows,
                    LB_SETTOPINDEX,
                    list_top(previous_top, index, page),
                    0,
                );
            }
        }
    }

    fn describe(&self, state: &DesktopState) {
        let row = self.selected(state);
        let action = row.and_then(|r| r.action.as_ref());
        title(
            self.detail,
            &row.map(|r| format!("{}\r\n{}", r.title, r.detail))
                .unwrap_or_default(),
        );
        let caption = row.map_or("", |r| r.button_title(state.ko));
        title(self.apply, caption);
        // SAFETY: Disabled buttons are omitted from keyboard navigation.
        unsafe {
            EnableWindow(self.apply, action.is_some().into());
        }
    }

    fn set_rows(
        &self,
        state: &DesktopState,
        previous: Option<&DesktopState>,
    ) -> Result<(), String> {
        let old = previous
            .filter(|s| s.section == state.section)
            .and_then(|s| self.selected(s));
        let next = old
            .and_then(|row| {
                state.rows.iter().position(|r| {
                    if row.action.is_some() {
                        r.action == row.action
                    } else {
                        r.title == row.title
                    }
                })
            })
            .unwrap_or(0);
        // SAFETY: Native listbox stores copies of strings. No pointers are kept
        // after LB_ADDSTRING. Suppress repaint only for this bounded rebuild.
        unsafe {
            let top = SendMessageW(self.rows, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            SendMessageW(self.rows, WM_SETREDRAW, 0, 0);
            SendMessageW(self.rows, LB_RESETCONTENT, 0, 0);
            let mut width = 0;
            let mut error = None;
            for row in &state.rows {
                let label = if row.detail.is_empty() {
                    row.title.clone()
                } else {
                    format!(
                        "{}   ·   {}",
                        row.title,
                        row.detail.replace(['\r', '\n'], " ")
                    )
                };
                let units = wide(&label);
                width = width.max(units.len().saturating_mul(scaled(15, self.dpi) as usize));
                if SendMessageW(self.rows, LB_ADDSTRING, 0, units.as_ptr() as isize) < 0 {
                    error = Some("Cannot populate the CodeRim list".to_string());
                    break;
                }
            }
            SendMessageW(self.rows, LB_SETHORIZONTALEXTENT, width, 0);
            if !state.rows.is_empty() {
                SendMessageW(self.rows, LB_SETCURSEL, next, 0);
                self.reveal(next, if old.is_some() { top } else { 0 });
            }
            SendMessageW(self.rows, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.rows, std::ptr::null(), 1);
            if let Some(error) = error {
                return Err(error);
            }
        }
        self.describe(state);
        Ok(())
    }

    pub fn update(
        &mut self,
        state: &DesktopState,
        previous: Option<&DesktopState>,
    ) -> Result<(), String> {
        let ko = state.ko;
        let search = state.can_search();
        if previous.is_none_or(|p| {
            p.section != state.section
                || p.can_search() != search
                || p.reviewing != state.reviewing
                || p.chart != state.chart
                || (state.section == Section::Notch && p.ring_samples() != state.ring_samples())
                || p.privacy != state.privacy
                || p.ko != state.ko
        }) {
            let reset = previous.is_none_or(|p| {
                p.section != state.section
                    || p.chart.as_ref().map(|c| &c.title) != state.chart.as_ref().map(|c| &c.title)
            });
            self.show_search = search;
            // SAFETY: Both controls and the fallback focus target are
            // children of this dashboard on the current GUI thread.
            unsafe {
                if !search && GetFocus() == self.search {
                    SetFocus(self.rows);
                }
                let mode = if search { SW_SHOWNA } else { SW_HIDE };
                ShowWindow(self.search_label, mode);
                ShowWindow(self.search, mode);
            }
            self.chart.update(state, reset);
            self.layout();
        }
        if previous.is_none_or(|p| p.section != state.section || p.ko != ko) {
            for (&control, section) in self.sections.iter().zip(Section::ALL) {
                title(control, section.title(ko));
                // SAFETY: BM_SETCHECK uses a Boolean as integer, never a pointer.
                unsafe {
                    SendMessageW(control, BM_SETCHECK, (section == state.section) as usize, 0);
                }
            }
            title(self.heading, state.section.title(ko));
            title(
                self.window.0,
                &format!("CodeRim · {} · Rust", state.section.title(ko)),
            );
            title(self.search_label, text(ko, "&Search", "검색(&S)"));
            title(self.refresh, text(ko, "Refresh · F5", "새로고침 · F5"));
            let hint = wide(text(ko, "Search · Ctrl+F", "검색 · Ctrl+F"));
            // SAFETY: EM_SETCUEBANNER copies the string during SendMessageW.
            unsafe {
                SendMessageW(self.search, EM_SETCUEBANNER, 1, hint.as_ptr() as isize);
            }
        }
        if previous.is_none_or(|p| p.status != state.status || p.privacy != state.privacy) {
            title(self.status, &state.status.replace('&', "&&"));
        }
        // Don't replace text that the user has entered since the engine sent this update.
        let editing = unsafe { GetFocus() == self.search };
        let query = if search { state.search.as_str() } else { "" };
        if (!editing
            || previous.is_none_or(|p| {
                p.section != state.section || p.privacy != state.privacy || p.can_search() != search
            }))
            && window_text(self.search) != query
        {
            title(self.search, query);
        }
        if previous.is_none_or(|p| {
            p.rows != state.rows
                || p.ko != ko
                || p.section != state.section
                || p.privacy != state.privacy
        }) {
            self.set_rows(state, previous)?;
        }
        Ok(())
    }

    pub fn command(&mut self, state: &DesktopState, id: usize, code: u32) -> Option<DesktopAction> {
        match (id, code) {
            (id, BN_CLICKED) if NAV.contains(&id) => {
                Some(DesktopAction::OpenSection(Section::ALL[id - NAV.start]))
            }
            (SEARCH, EN_CHANGE) if state.can_search() => {
                let term = window_text(self.search);
                (term != state.search).then_some(DesktopAction::Search(term))
            }
            (ROWS, LBN_SELCHANGE) => {
                self.describe(state);
                None
            }
            (ROWS, LBN_DBLCLK) | (APPLY, BN_CLICKED) => self.selected(state)?.action.clone(),
            (REFRESH, BN_CLICKED) => Some(DesktopAction::Refresh),
            (id, BN_CLICKED) => {
                let action = self.chart.command(state, id);
                self.layout();
                action
            }
            _ => None,
        }
    }

    pub fn shortcut(&self, state: &DesktopState, msg: &MSG) -> Option<Option<DesktopAction>> {
        if msg.message != WM_KEYDOWN {
            return None;
        }
        // SAFETY: User input is evaluated on the thread which received the message.
        let ctrl = unsafe { GetKeyState(VK_CONTROL.into()) } < 0;
        let key = msg.wParam as u16;
        if key == VK_ESCAPE {
            self.hide();
            return Some(None);
        }
        if key == VK_F5 {
            return Some(Some(DesktopAction::Refresh));
        }
        // SAFETY: All focus changes are confined to controls owned by this thread.
        let focus = unsafe { GetFocus() };
        if key == VK_RETURN && (focus == self.rows || focus == self.search) {
            return Some(self.selected(state).and_then(|r| r.action.clone()));
        }
        if !ctrl {
            return None;
        }
        match key {
            VK_F if state.can_search() => {
                unsafe {
                    SetFocus(self.search);
                    SendMessageW(self.search, EM_SETSEL, 0, -1);
                }
                Some(None)
            }
            VK_U => Some(Some(DesktopAction::OpenSection(Section::Usage))),
            VK_OEM_COMMA => Some(Some(DesktopAction::OpenSection(Section::General))),
            VK_Q => Some(Some(DesktopAction::Quit)),
            _ => None,
        }
    }
}

// Synthetic flow checks use the same list, selection notifications, action
// button and section controls as the interactive dashboard.
impl Dashboard {
    fn read_row(&self, index: usize) -> Result<String, String> {
        // SAFETY: The private LBS_HASSTRINGS list belongs to this UI thread.
        // No message is dispatched between measuring and copying this row.
        unsafe {
            let size = SendMessageW(self.rows, LB_GETTEXTLEN, index, 0);
            if !(1..=65536).contains(&size) {
                return Err("Missing or oversized settings row".into());
            }
            let mut units = vec![0u16; size as usize + 1];
            let copied = SendMessageW(self.rows, LB_GETTEXT, index, units.as_mut_ptr() as isize);
            if !(1..=size).contains(&copied) {
                return Err("Could not read settings row".into());
            }
            Ok(String::from_utf16_lossy(&units[..copied as usize]))
        }
    }

    pub fn prepare_flow_click(
        &self,
        state: &DesktopState,
        expected: &DesktopAction,
    ) -> Result<HWND, String> {
        if let DesktopAction::Command(key) = expected
            && let Some(index) = state.chart.as_ref().and_then(|c| {
                c.bars
                    .iter()
                    .position(|bar| bar.action.as_deref() == Some(key.as_str()))
            })
        {
            // This synthetic flow selects a bar on the first seven-day page.
            if index >= 7 {
                return Err("Requested chart button is on another page".into());
            }
            // SAFETY: The button is a child control with a stable integer ID.
            let button = unsafe { GetDlgItem(self.window.0, (super::chart::FIRST + index) as i32) };
            if button.is_null() {
                return Err("Missing native chart button".into());
            }
            return Ok(button);
        }
        if let DesktopAction::Disconnect(id) = expected {
            // Read the labels that reached the native list, including all
            // counters on rows without an action of their own.
            for (index, row) in state.rows.iter().enumerate() {
                let label = self.read_row(index)?;
                if !label.starts_with(&row.title)
                    || !label.ends_with(&row.detail.replace(['\r', '\n'], " "))
                {
                    return Err(format!("Missing native {id} detail at row {index}"));
                }
            }
        }
        if let DesktopAction::OpenSection(section) = expected {
            let index = Section::ALL
                .into_iter()
                .position(|s| s == *section)
                .ok_or("Missing section")?;
            let button = self.sections[index];
            if window_text(button) != section.title(state.ko) {
                return Err("Wrong native section label".into());
            }
            return Ok(button);
        }
        let index = state
            .rows
            .iter()
            .position(|row| row.action.as_ref() == Some(expected))
            .ok_or("Missing command in engine rows")?;
        if !self.read_row(index)?.starts_with(&state.rows[index].title) {
            return Err("Native command label differs from engine state".into());
        }
        // SAFETY: LB_SETCURSEL is programmatic, so explicitly send the same
        // selection notification as keyboard or pointer navigation.
        unsafe {
            let top = SendMessageW(self.rows, LB_GETTOPINDEX, 0, 0).max(0) as usize;
            if IsWindowVisible(self.rows) == 0
                || SendMessageW(self.rows, LB_SETCURSEL, index, 0) < 0
                || self.selection() != Some(index)
            {
                return Err("Could not select native command row".into());
            }
            self.reveal(index, top);
            let mut client = RECT::default();
            let mut selected = RECT::default();
            if GetClientRect(self.rows, &mut client) == 0
                || SendMessageW(
                    self.rows,
                    LB_GETITEMRECT,
                    index,
                    (&mut selected as *mut RECT) as isize,
                ) < 0
                || selected.top < 0
                || selected.bottom > client.bottom
                || selected.bottom <= selected.top
            {
                return Err("Selected command row is outside the native list viewport".into());
            }
            SendMessageW(
                self.window.0,
                WM_COMMAND,
                ROWS | ((LBN_SELCHANGE as usize) << 16),
                self.rows as isize,
            );
        }
        Ok(self.apply)
    }

    pub fn verify_usage(&self, state: &DesktopState) -> Result<(), String> {
        if state.section != Section::Usage
            || window_text(self.heading) != Section::Usage.title(state.ko)
        {
            return Err("Usage section is not selected".into());
        }
        // SAFETY: Read the live private listbox and first chart control.
        unsafe {
            if SendMessageW(self.rows, LB_GETCOUNT, 0, 0) != state.rows.len() as isize {
                return Err("Usage row count differs from engine state".into());
            }
            let bar = state
                .chart
                .as_ref()
                .and_then(|c| c.bars.first())
                .ok_or("Usage chart is empty")?;
            let button = GetDlgItem(self.window.0, super::chart::FIRST as i32);
            if button.is_null()
                || IsWindowVisible(button) == 0
                || !window_text(button).contains(&format!(" · {} · ", bar.value))
            {
                return Err("Native chart is missing its numeric value".into());
            }
            windows_sys::Win32::Graphics::Gdi::UpdateWindow(button);
        }
        for (index, row) in state.rows.iter().enumerate() {
            let label = self.read_row(index)?;
            if label.starts_with(&row.title)
                && row.detail.chars().any(|c| c.is_ascii_digit())
                && label.contains(&row.detail.replace(['\r', '\n'], " "))
            {
                return Ok(());
            }
        }
        Err("No numeric usage row reached the native list".into())
    }
}
