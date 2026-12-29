//! The chart consists of owner-drawn native buttons. Their ordinary Win32
//! names contain the full value and legend for keyboard and Narrator users.
use super::{
    dashboard::{child, title},
    graphics::{Object, draw_preview, label},
};
use crate::model::{Area, scaled, text};
use coderim_presentation::{Chart, DesktopAction, DesktopState, RingSample, Section};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::Gdi::*,
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const HEADER: usize = 300;
const BACK: usize = 301;
const NEXT: usize = 302;
pub(super) const FIRST: usize = 310;
const COLUMNS: usize = 7;

#[derive(Clone)]
struct Column {
    label: String,
    value: i64,
    fraction: f64,
    preview: Option<RingSample>,
}

thread_local! {
    static COLUMNS_DATA: RefCell<Vec<Column>> = const {RefCell::new(Vec::new())};
}

pub(super) fn draw(item: &DRAWITEMSTRUCT) -> bool {
    let Some(index) = (item.CtlID as usize)
        .checked_sub(FIRST)
        .filter(|i| *i < COLUMNS)
    else {
        return false;
    };
    let Some(column) = COLUMNS_DATA.with(|data| data.borrow().get(index).cloned()) else {
        return false;
    };
    let dc = item.hDC;
    let r = item.rcItem;
    let w = r.right - r.left;
    let h = r.bottom - r.top;
    // SAFETY: DRAWITEMSTRUCT, HWND and HDC belong to this WM_DRAWITEM callback.
    // The system brushes stay borrowed, and we restore the device context.
    unsafe {
        let scale = |n| scaled(n, GetDpiForWindow(item.hwndItem));
        let saved = SaveDC(dc);
        if let Some(sample) = column.preview {
            let drawn = draw_preview(dc, r, sample);
            if saved != 0 {
                RestoreDC(dc, saved);
            }
            return drawn;
        }
        FillRect(
            dc,
            &r,
            GetSysColorBrush(if item.itemState & ODS_SELECTED != 0 {
                COLOR_BTNFACE
            } else {
                COLOR_WINDOW
            }),
        );
        let margin = scale(5).min(w / 4);
        let line = scale(17).min(h / 3);
        let height = ((h - 2 * line).max(0) as f64 * column.fraction).round() as i32;
        let bar = RECT {
            left: r.left + margin,
            right: r.right - margin,
            top: r.bottom - line - height,
            bottom: r.bottom - line,
        };
        if height > 0 {
            FillRect(dc, &bar, GetSysColorBrush(COLOR_HIGHLIGHT));
        }
        let font = Object::font(scale(12), FW_SEMIBOLD);
        SetBkMode(dc, TRANSPARENT as i32);
        let legend = Area {
            x: r.left,
            y: r.bottom - line,
            width: w,
            height: line,
        };
        let color = GetSysColor(COLOR_WINDOWTEXT);
        label(dc, &font, legend, &column.label, color, true);
        label(
            dc,
            &font,
            Area {
                y: bar.top - line,
                ..legend
            },
            &column.value.to_string(),
            color,
            true,
        );
        if item.itemState & ODS_FOCUS != 0 {
            DrawFocusRect(dc, &r);
        }
        if saved != 0 {
            RestoreDC(dc, saved);
        }
    }
    true
}

pub(super) struct ChartView {
    header: HWND,
    back: HWND,
    next: HWND,
    bars: [HWND; COLUMNS],
    start: usize,
    length: usize,
}

impl ChartView {
    pub fn build(owner: HWND) -> Result<Self, String> {
        let header = child(owner, HEADER, w!("STATIC"), 0)?;
        let back = child(owner, BACK, w!("BUTTON"), WS_TABSTOP)?;
        let next = child(owner, NEXT, w!("BUTTON"), WS_TABSTOP)?;
        let mut bars = [null_mut(); COLUMNS];
        for (i, control) in bars.iter_mut().enumerate() {
            *control = child(
                owner,
                FIRST + i,
                w!("BUTTON"),
                WS_TABSTOP | BS_OWNERDRAW as u32,
            )?;
        }
        Ok(Self {
            header,
            back,
            next,
            bars,
            start: 0,
            length: 0,
        })
    }

    fn data(state: &DesktopState) -> Option<&Chart> {
        state.chart.as_ref().filter(|c| {
            !state.reviewing
                && !state.privacy
                && state.section == Section::Usage
                && !c.bars.is_empty()
        })
    }

    pub fn update(&mut self, state: &DesktopState, reset: bool) {
        if !state.reviewing && state.section == Section::Notch {
            let samples = state.ring_samples();
            self.start = 0;
            self.length = samples.len();
            title(self.header, state.sample_title());
            COLUMNS_DATA.with(|data| {
                *data.borrow_mut() = samples
                    .into_iter()
                    .map(|sample| Column {
                        label: String::new(),
                        value: 0,
                        fraction: 0.,
                        preview: Some(sample),
                    })
                    .collect();
            });
            for (index, control) in self.bars.iter().enumerate() {
                let label = samples
                    .get(index)
                    .map(|sample| format!("{} · {}%", state.sample_title(), sample.percent))
                    .unwrap_or_default();
                title(*control, &label);
                // SAFETY: The live dashboard owns these preview controls.
                unsafe {
                    EnableWindow(*control, 0);
                    InvalidateRect(*control, null(), 0);
                }
            }
            return;
        }
        let data = Self::data(state);
        let bars = data.map_or(&[][..], |c| c.bars.as_slice());
        self.length = bars.len();
        if reset || self.start >= bars.len() {
            self.start = 0;
        }
        let end = (self.start + COLUMNS).min(bars.len());
        let page = &bars[self.start..end];
        let max = bars
            .iter()
            .map(|b| b.value)
            .max()
            .unwrap_or_default()
            .max(1);
        COLUMNS_DATA.with(|d| {
            *d.borrow_mut() = page
                .iter()
                .map(|b| Column {
                    label: b.label.clone(),
                    value: b.value,
                    fraction: b.value.max(0) as f64 / max as f64,
                    preview: None,
                })
                .collect()
        });
        let heading = data
            .map(|c| {
                format!(
                    "{}   {}–{} / {}",
                    c.title.replace('&', "&&"),
                    self.start + 1,
                    end,
                    bars.len()
                )
            })
            .unwrap_or_default();
        title(self.header, &heading);
        title(self.next, text(state.ko, "Next", "다음"));
        title(self.back, text(state.ko, "Previous", "이전"));
        // SAFETY: All button labels are copied, including empty replacements
        // that remove previous accessible names when screen sharing starts.
        unsafe {
            for (i, control) in self.bars.iter().enumerate() {
                let name = page
                    .get(i)
                    .map(|b| format!("{} · {} · {}", b.label, b.value, b.detail))
                    .unwrap_or_default();
                title(*control, &name.replace('&', "&&"));
                EnableWindow(
                    *control,
                    page.get(i).is_some_and(|bar| bar.action.is_some()).into(),
                );
                InvalidateRect(*control, null(), 0);
            }
            EnableWindow(self.back, (self.start != 0).into());
            EnableWindow(self.next, (end < self.length).into());
        }
    }

    pub fn command(&mut self, state: &DesktopState, id: usize) -> Option<DesktopAction> {
        let chart = Self::data(state)?;
        match id {
            BACK if self.start > 0 => self.start = self.start.saturating_sub(COLUMNS),
            NEXT if self.start + COLUMNS < self.length => self.start += COLUMNS,
            _ => {
                let index = id.checked_sub(FIRST).filter(|i| *i < COLUMNS)?;
                return chart
                    .bars
                    .get(self.start + index)?
                    .action
                    .clone()
                    .map(DesktopAction::Command);
            }
        }
        self.update(state, false);
        // SAFETY: Focus remains in the chart when the paging button disables.
        unsafe {
            SetFocus(self.bars[0]);
        }
        None
    }

    pub fn layout(&self, area: Area, font: &Object, dpi: u32) -> i32 {
        let visible = self.length > 0 && area.height >= scaled(127, dpi);
        let height = if visible {
            (area.height / 3).clamp(scaled(70, dpi), scaled(156, dpi))
        } else {
            0
        };
        let page = (self.length - self.start).min(COLUMNS);
        let multi = self.length > COLUMNS;
        let controls = scaled(24, dpi);
        let button = if multi { scaled(86, dpi) } else { 0 };
        let left = area.x + area.width - 2 * button;
        let place = |control: HWND, x, y, width: i32, height: i32, show: bool| {
            // SAFETY: The owning dashboard holds the font for all child controls.
            unsafe {
                SendMessageW(control, WM_SETFONT, font.handle() as usize, 0);
                let visibility = if visible && show {
                    SWP_SHOWWINDOW
                } else {
                    SWP_HIDEWINDOW
                };
                SetWindowPos(
                    control,
                    null_mut(),
                    x,
                    y,
                    width.max(1),
                    height.max(1),
                    SWP_NOACTIVATE | SWP_NOZORDER | visibility,
                );
            }
        };
        place(
            self.header,
            area.x,
            area.y,
            area.width - 2 * button,
            controls,
            true,
        );
        place(self.back, left, area.y, button, controls, multi);
        place(self.next, left + button, area.y, button, controls, multi);
        for (i, &bar) in self.bars.iter().enumerate() {
            let width = area.width / page.max(1) as i32;
            place(
                bar,
                area.x + i as i32 * width,
                area.y + controls,
                width,
                height - controls,
                i < page,
            );
        }
        if visible { height + scaled(6, dpi) } else { 0 }
    }
}

impl Drop for ChartView {
    fn drop(&mut self) {
        COLUMNS_DATA.with(|data| data.borrow_mut().clear());
    }
}
