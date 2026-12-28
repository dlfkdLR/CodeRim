//! Layout and UI policy, with no dependence on monitor handles or a message queue.
use coderim_presentation::{
    Controls, DesktopAction, DesktopState, Edge, Ring, RingStyle, Section, Size,
};

pub(crate) fn scaled(value: i32, dpi: u32) -> i32 {
    ((value as i64 * dpi.clamp(48, 960) as i64 + 48) / 96) as i32
}

/// Preserve the user's scroll position when possible, while keeping the
/// current keyboard selection fully inside a list of complete rows.
pub(crate) fn list_top(previous: usize, selection: usize, page: usize) -> usize {
    previous.clamp(selection.saturating_sub(page.saturating_sub(1)), selection)
}

#[test]
fn provider_list_scrolls_across_every_selection_in_both_directions() {
    for page in [1, 4, 11, 24, 48, 72] {
        let mut top = 0;
        for selected in (0..70).chain((0..70).rev()) {
            top = list_top(top, selected, page);
            assert!((top..top + page).contains(&selected));
            assert_eq!(list_top(top, selected, page), top);
        }
        assert_eq!(top, 0);
    }
    assert_eq!(list_top(0, 71, 0), 71);
    assert_eq!(list_top(51, 1, 10), 1);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Area {
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Panel {
    pub bounds: Area,
    pub vertical: bool,
    /// Distance between the centers of two adjacent rings in physical pixels.
    pub step: i32,
    pub first: usize,
    pub count: usize,
    pub expanded: bool,
    pub edge: Edge,
    content_y: i32,
    content_height: i32,
    controls: Area,
    pub activity_count: usize,
    activity_y: i32,
    row_height: i32,
    preview: Area,
    preview_header: i32,
    line_height: i32,
    preview_lines: usize,
    button_width: i32,
}

/// One stable inspector follows the selected ring on every screen edge.
/// Reserve the same number of rows for all services to keep pointer targets
/// from moving when the user skims across the rail.
pub(crate) struct Preview<'a> {
    pub title: String,
    pub title_area: Area,
    pub button: Area,
    pub button_title: &'static str,
    pub action: DesktopAction,
    pub lines: &'a [String],
}

fn anchor(offset: f64, travel: i32) -> i32 {
    let offset = if offset.is_finite() {
        offset.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    ((offset + 1.0) * f64::from(travel) * 0.5).round() as i32
}

fn position_offset(state: &DesktopState, dpi: u32, travel: i32) -> f64 {
    if travel <= 0 {
        return 0.;
    }
    // One half of the available travel corresponds to a normalized offset
    // of one. Only clamp for layout, so a smaller temporary work area cannot
    // overwrite the preferred distance when the original screen returns.
    let offset = match state.windows_position.offset_dip {
        Some(dip) => dip * f64::from(dpi.clamp(48, 960)) / (48. * f64::from(travel)),
        None => state.offset,
    };
    if offset.is_nan() {
        0.
    } else {
        offset.clamp(-1., 1.)
    }
}

/// Windows adds the live monitor choices beside the placement controls.
/// Rebuild rather than retaining handles when a display is unplugged.
pub fn display_rows(state: &mut DesktopState, mut displays: Vec<u32>) {
    if state.section != Section::Notch {
        return;
    }
    state
        .rows
        .retain(|row| !matches!(row.action, Some(DesktopAction::SetWindowsPosition(_))));
    let Some(at) = state
        .rows
        .iter()
        .position(|row| matches!(row.action, Some(DesktopAction::SetOffset(_))))
    else {
        // This may be the confirmation page for a completely different action.
        return;
    };
    displays.sort_unstable();
    displays.dedup();
    let position = state.windows_position;
    let missing = position.display.filter(|n| !displays.contains(n));
    let ko = state.ko;
    let rows = std::iter::once(None)
        .chain(displays.into_iter().map(Some))
        .map(|display| {
            let title = match display {
                Some(id) => format!("{} {id}", text(ko, "Display", "디스플레이")),
                None => text(ko, "Follow primary display", "기본 디스플레이 사용").into(),
            };
            let detail = if display == position.display {
                text(ko, "Selected", "선택됨").into()
            } else if display.is_none()
                && let Some(id) = missing
            {
                if ko {
                    format!("디스플레이 {id} 연결 해제 · 임시 사용 중")
                } else {
                    format!("Display {id} disconnected · Using primary temporarily")
                }
            } else {
                String::new()
            };
            coderim_presentation::Row {
                title,
                detail,
                action: Some(DesktopAction::SetWindowsPosition(
                    coderim_presentation::WindowsPosition {
                        display,
                        ..position
                    },
                )),
            }
        });
    state.rows.splice(at..at, rows);
}

impl Panel {
    /// Coordinates are signed. The monitor left of the primary display has a negative origin.
    pub fn place(state: &DesktopState, work: Area, dpi: u32, hover: bool, first: usize) -> Self {
        let vertical = matches!(state.edge, Edge::Right | Edge::Left);
        let expanded = !state.hover || hover;
        let (length, depth) = if vertical {
            (work.height.max(1), work.width.max(1))
        } else {
            (work.width.max(1), work.height.max(1))
        };
        let step = scaled(
            match state.size {
                Size::Small => 44,
                Size::Medium => 54,
                Size::Large => 66,
            },
            dpi,
        )
        .min(length)
        .min(depth)
        .max(1);
        let detail = if expanded && !vertical {
            scaled(62, dpi).min(depth - step)
        } else {
            0
        };
        let row_height = scaled(43, dpi);
        let available = if vertical { length } else { depth };
        let room = available - step - detail;
        let controls = if expanded && room >= scaled(34, dpi) && work.width >= scaled(192, dpi) {
            scaled(34, dpi)
        } else {
            0
        };
        let activity_count = if expanded && !state.privacy {
            state
                .activity
                .len()
                .min(3)
                .min(((room - controls) / row_height) as usize)
        } else {
            0
        };
        let activity_height = activity_count as i32 * row_height;
        let preview_header = scaled(32, dpi);
        let line_height = scaled(21, dpi);
        let button_width = scaled(106, dpi);
        let available_lines = ((room - controls - activity_height - preview_header) / line_height)
            .clamp(0, 6) as usize;
        let preview_lines = if expanded && !state.privacy && work.width >= scaled(266, dpi) {
            state
                .rings
                .iter()
                .map(|ring| ring.details.len())
                .max()
                .unwrap_or_default()
                .min(available_lines)
        } else {
            0
        };
        let preview_height = if preview_lines > 0 {
            preview_header + preview_lines as i32 * line_height
        } else {
            0
        };
        let expanded_width = scaled(if preview_lines > 0 { 384 } else { 330 }, dpi);
        let reserved = controls + activity_height + preview_height;
        let max_count = if vertical {
            (length - reserved) / step
        } else {
            length / step
        };
        let count = state.rings.len().max(1).min(max_count as usize);
        let first = first.min(state.rings.len().saturating_sub(count));
        let rail = step * count as i32;
        let offset = position_offset(state, dpi, length - rail);
        let panel_length = if vertical {
            rail + reserved
        } else if expanded {
            rail.max(expanded_width).min(length)
        } else {
            rail
        };
        let panel_depth = if !vertical {
            step + detail + reserved
        } else if expanded {
            (step + scaled(246, dpi)).max(expanded_width).min(depth)
        } else {
            step
        };
        let leading = match state.controls {
            Controls::Leading => true,
            Controls::Trailing => false,
            Controls::Automatic => {
                if vertical {
                    offset > 0.0
                } else {
                    state.edge == Edge::Bottom
                }
            }
        };
        let first_y = if leading { controls } else { 0 };
        let content_height = if vertical { rail } else { step + detail };
        // Grow upward for a bottom rail or rings near the lower corner.
        // Keep the active ring under the pointer as the inspector opens.
        let (content_y, preview_y, activity_y) =
            if state.edge == Edge::Bottom || (vertical && offset > 0.) {
                (
                    first_y + activity_height + preview_height,
                    first_y + activity_height,
                    first_y,
                )
            } else {
                (
                    first_y,
                    first_y + content_height,
                    first_y + content_height + preview_height,
                )
            };
        // Grow toward free work area first so the first hover does not
        // accidentally move the pointer from its ring to a command.
        let start = if vertical {
            (anchor(offset, length - rail) - content_y).clamp(0, length - panel_length)
        } else {
            (anchor(offset, length - rail) - (panel_length - rail) / 2)
                .clamp(0, length - panel_length)
        };
        let (width, height, x, y) = match state.edge {
            Edge::Left => (panel_depth, panel_length, 0, start),
            Edge::Right => (panel_depth, panel_length, depth - panel_depth, start),
            Edge::Top => (panel_length, panel_depth, start, 0),
            Edge::Bottom => (panel_length, panel_depth, start, depth - panel_depth),
        };
        Self {
            bounds: Area {
                x: work.x + x,
                y: work.y + y,
                width,
                height,
            },
            vertical,
            step,
            first,
            count,
            expanded,
            edge: state.edge,
            content_y,
            content_height,
            controls: Area {
                x: 0,
                y: if leading { 0 } else { height - controls },
                width,
                height: controls,
            },
            activity_count,
            activity_y,
            row_height,
            preview: Area {
                x: 0,
                y: preview_y,
                width,
                height: preview_height,
            },
            preview_header,
            line_height,
            preview_lines,
            button_width,
        }
    }

    fn travel(self, work: Area) -> i32 {
        let length = if self.vertical {
            work.height
        } else {
            work.width
        };
        (length - self.step * self.count as i32).max(0)
    }

    pub fn offset(self, state: &DesktopState, work: Area, dpi: u32) -> f64 {
        position_offset(state, dpi, self.travel(work))
    }

    pub fn drag_position(
        self,
        work: Area,
        dpi: u32,
        display: Option<u32>,
        offset: f64,
    ) -> coderim_presentation::WindowsPosition {
        let dip = offset * f64::from(self.travel(work)) * 48. / f64::from(dpi.clamp(48, 960));
        coderim_presentation::WindowsPosition {
            display,
            offset_dip: Some(dip),
        }
    }

    pub fn move_to(&mut self, work: Area, offset: f64) {
        let rail = self.step * self.count as i32;
        if self.vertical {
            self.bounds.y = work.y
                + (anchor(offset, (work.height - rail).max(0)) - self.content_y)
                    .clamp(0, (work.height - self.bounds.height).max(0));
        } else {
            self.bounds.x = work.x
                + (anchor(offset, (work.width - rail).max(0)) - (self.bounds.width - rail) / 2)
                    .clamp(0, (work.width - self.bounds.width).max(0));
        }
    }

    pub fn controls(self, ko: bool) -> impl Iterator<Item = (Area, &'static str, DesktopAction)> {
        [
            (
                text(ko, "Settings", "설정"),
                DesktopAction::OpenSection(Section::General),
            ),
            (
                text(ko, "Providers", "제공업체"),
                DesktopAction::OpenSection(Section::Providers),
            ),
            (text(ko, "Refresh", "새로고침"), DesktopAction::Refresh),
        ]
        .into_iter()
        .enumerate()
        .filter(move |_| self.controls.height > 0)
        .map(move |(i, (label, action))| {
            let x = self.controls.width * i as i32 / 3;
            let width = self.controls.width * (i as i32 + 1) / 3 - x;
            (
                Area {
                    x,
                    width,
                    ..self.controls
                },
                label,
                action,
            )
        })
    }

    pub fn activity_area(self, index: usize) -> Area {
        Area {
            x: 0,
            width: self.bounds.width,
            height: self.row_height,
            y: self.activity_y + self.row_height * index as i32,
        }
    }

    pub fn preview(self, state: &DesktopState, selected: usize) -> Option<Preview<'_>> {
        if state.privacy || self.preview_lines == 0 {
            return None;
        }
        let ring = state.rings.get(selected)?;
        let overflow = ring.details.len().saturating_sub(self.preview_lines);
        let mut title = format!("{} · {}", ring.label, text(state.ko, "Limits", "한도"));
        if overflow > 0 {
            title.push_str(&format!("  +{overflow}"));
        }
        let title_area = Area {
            height: self.preview_header,
            width: self.preview.width - self.button_width,
            ..self.preview
        };
        let button = Area {
            x: title_area.width,
            width: self.button_width,
            ..title_area
        };
        let button_title = if matches!(ring.id.as_str(), "codex" | "claude") {
            text(state.ko, "Accounts…", "계정…")
        } else {
            text(state.ko, "Settings…", "설정…")
        };
        Some(Preview {
            title,
            title_area,
            button,
            button_title,
            action: DesktopAction::OpenAccounts(ring.id.clone()),
            lines: &ring.details[..self.preview_lines.min(ring.details.len())],
        })
    }

    pub fn preview_line(self, index: usize) -> Area {
        Area {
            y: self.preview.y + self.preview_header + self.line_height * index as i32,
            height: self.line_height,
            ..self.preview
        }
    }

    pub fn action_at(
        self,
        state: &DesktopState,
        x: i32,
        y: i32,
        selected: usize,
    ) -> Option<DesktopAction> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        let (dx, dy) = (x - self.bounds.x, y - self.bounds.y);
        for (area, _, action) in self.controls(state.ko) {
            if area.contains(dx, dy) {
                return Some(action);
            }
        }
        for i in 0..self.activity_count {
            if !state.privacy && self.activity_area(i).contains(dx, dy) {
                return state.activity.get(i)?.action.clone();
            }
        }
        if self.preview.contains(dx, dy) {
            let preview = self.preview(state, selected)?;
            if preview.button.contains(dx, dy) {
                return Some(preview.action);
            }
            return Some(ring_action(state, Some(selected)));
        }
        let index = self.index(x, y).or_else(|| {
            (!self.vertical && self.expanded && self.detail_area(0).contains(dx, dy))
                .then_some(selected)
        });
        index.map(|index| ring_action(state, Some(index)))
    }

    pub fn ring_area(self, slot: usize) -> Area {
        let index = slot as i32 * self.step;
        let (x, y) = match self.edge {
            Edge::Left => (0, self.content_y + index),
            Edge::Right => (self.bounds.width - self.step, self.content_y + index),
            Edge::Top | Edge::Bottom => (
                (self.bounds.width - self.step * self.count as i32) / 2 + index,
                self.content_y
                    + if self.edge == Edge::Top {
                        0
                    } else {
                        self.content_height - self.step
                    },
            ),
        };
        Area {
            x,
            y,
            width: self.step,
            height: self.step,
        }
    }

    pub fn detail_area(self, slot: usize) -> Area {
        if self.vertical {
            Area {
                x: if self.edge == Edge::Left {
                    self.step
                } else {
                    0
                },
                y: self.content_y + slot as i32 * self.step,
                width: self.bounds.width - self.step,
                height: self.step,
            }
        } else {
            Area {
                x: 0,
                y: self.content_y + if self.edge == Edge::Top { self.step } else { 0 },
                width: self.bounds.width,
                height: self.content_height - self.step,
            }
        }
    }

    pub fn index(self, x: i32, y: i32) -> Option<usize> {
        if !self.bounds.contains(x, y) {
            return None;
        }
        let (x, y) = (x - self.bounds.x, y - self.bounds.y);
        (0..self.count)
            .find(|&slot| {
                self.ring_area(slot).contains(x, y)
                    || (self.vertical && self.expanded && self.detail_area(slot).contains(x, y))
            })
            .map(|slot| self.first + slot)
    }

    /// Keep the original pick point fixed while dragging. Return an offset that is
    /// resolution independent and can be restored on a different monitor layout.
    pub fn drag_offset(self, work: Area, x: i32, y: i32, grab: i32) -> f64 {
        let rail = self.count as i32 * self.step;
        let (travel, position) = if self.vertical {
            (work.height - rail, y - work.y + self.content_y)
        } else {
            (
                work.width - rail,
                x - work.x + (self.bounds.width - rail) / 2,
            )
        };
        if travel <= 0 {
            return 0.0;
        }
        (2.0 * f64::from(position - grab) / f64::from(travel) - 1.0).clamp(-1.0, 1.0)
    }

    pub fn next(self, forward: bool, total: usize) -> usize {
        if forward {
            self.first
                .saturating_add(1)
                .min(total.saturating_sub(self.count))
        } else {
            self.first.saturating_sub(1)
        }
    }
}

pub fn text(ko: bool, en: &'static str, kr: &'static str) -> &'static str {
    if ko { kr } else { en }
}

pub fn percent(ring: &Ring, remaining: bool) -> Option<f64> {
    let used = ring.used_percent.filter(|v| v.is_finite() && *v >= 0.0)?;
    Some(if remaining {
        (100.0 - used).clamp(0.0, 100.0)
    } else {
        used
    })
}

pub fn accent(style: RingStyle, ring: &Ring) -> [u8; 3] {
    style.color(ring.used_percent, ring.color)
}

pub fn name(state: &DesktopState, ring: &Ring) -> String {
    let value = percent(ring, state.remaining)
        .map(|p| {
            let metric = if state.remaining {
                text(state.ko, "left", "잔여")
            } else {
                text(state.ko, "used", "사용")
            };
            format!(" · {p:.0}% {metric}")
        })
        .unwrap_or_default();
    if state.privacy {
        format!("{}{}", ring.id, value)
    } else {
        format!("{}{}", ring.label, value)
    }
}

pub fn detail(state: &DesktopState, ring: &Ring) -> String {
    let mut parts = Vec::new();
    if let Some(status) = ring.activity.label(state.ko) {
        parts.push(status);
    }
    parts.push(ring.state.as_str());
    if !state.privacy {
        parts.push(&ring.detail);
    }
    if let Some(reset) = &ring.reset {
        parts.push(reset);
    }
    parts.retain(|s| !s.is_empty());
    parts.join(" · ")
}

pub fn panel_name(state: &DesktopState, panel: Panel, selected: usize) -> String {
    let mut labels = vec![text(state.ko, "CodeRim usage", "CodeRim 사용량").to_string()];
    for ring in state.rings.iter().skip(panel.first).take(panel.count) {
        labels.push(format!("{} {}", name(state, ring), detail(state, ring)));
    }
    if state.rings.is_empty() {
        labels.push(text(state.ko, "Connect a provider", "제공업체 연결").into());
    }
    if let Some(preview) = panel.preview(state, selected) {
        labels.push(preview.title);
        labels.extend(preview.lines.iter().cloned());
        labels.push(preview.button_title.into());
    }
    if !state.privacy {
        for row in state.activity.iter().take(panel.activity_count) {
            labels.push(format!("{} {}", row.title, row.detail));
        }
    }
    for (_, label, _) in panel.controls(state.ko) {
        labels.push(label.to_owned());
    }
    labels.join(" · ")
}

pub fn ring_action(state: &DesktopState, index: Option<usize>) -> DesktopAction {
    index
        .and_then(|i| state.rings.get(i))
        .map(|ring| DesktopAction::SelectProvider(ring.id.clone()))
        .unwrap_or(DesktopAction::OpenSection(Section::Providers))
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16()
        .filter(|&unit| unit != 0)
        .chain([0])
        .collect()
}

/// Truncate by Unicode scalar, leaving a terminator even for a full shell buffer.
pub fn write_wide(buffer: &mut [u16], s: &str) {
    buffer.fill(0);
    let mut used = 0;
    for c in s.chars().filter(|ch| *ch != '\0') {
        if used + c.len_utf16() >= buffer.len() {
            break;
        }
        used += c.encode_utf16(&mut buffer[used..]).len();
    }
}

/// ICO files have one directory entry for each supported pixel size.
/// Parse offsets within the embedded resource before calling the Windows decoder.
pub fn icon_image(ico: &[u8], requested: u32) -> Option<&[u8]> {
    if ico.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = u16::from_le_bytes(ico.get(4..6)?.try_into().ok()?) as usize;
    let entries = ico.get(6..6 + count * 16)?;
    entries
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|entry| {
            let size = u32::from(entry[0]);
            let size = if size == 0 { 256 } else { size };
            let len = u32::from_le_bytes(entry[8..12].try_into().ok()?) as usize;
            let start = u32::from_le_bytes(entry[12..16].try_into().ok()?) as usize;
            let image = ico.get(start..start.checked_add(len)?)?;
            (start >= 6 + entries.len() && !image.is_empty())
                .then_some(((requested.abs_diff(size), size < requested), image))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, data)| data)
}

pub const ICON: &[u8] =
    include_bytes!("../../../../Windows/src/CodeRim.Windows/Assets/CodeRim.ico");

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Area = Area {
        x: -1920,
        y: -400,
        width: 1920,
        height: 1032,
    };

    #[test]
    fn display_selection_handles_disconnect_and_does_not_duplicate_rows() {
        use coderim_presentation::{Row, WindowsPosition};
        let device = WindowsPosition::display_number;
        assert_eq!(device(r"\\.\DISPLAY12"), Some(12));
        assert_eq!(device(r"\\.\display2"), Some(2));
        for name in [
            r"DISPLAY1",
            r"\\.\DISPLAY",
            r"\\.\DISPLAY+2",
            r"\\.\DISPLAY1\path",
        ] {
            assert_eq!(device(name), None);
        }
        let mut state = DesktopState::sample();
        state.section = Section::Notch;
        display_rows(&mut state, vec![1, 2]);
        assert_eq!(state.rows.len(), 1);
        state.rows = vec![Row {
            action: Some(DesktopAction::SetOffset(0.)),
            ..Row::default()
        }];
        state.windows_position = WindowsPosition {
            display: Some(2),
            offset_dip: Some(-48.),
        };
        display_rows(&mut state, vec![1]);
        assert!(state.rows[0].detail.contains("disconnected"));
        assert_eq!(state.windows_position.display, Some(2));
        state.ko = true;
        for _ in 0..2 {
            display_rows(&mut state, vec![2, 1, 1]);
            assert_eq!(state.rows.len(), 4);
            assert_eq!(state.rows[2].detail, "선택됨");
            assert_eq!(
                state.rows[1].action,
                Some(DesktopAction::SetWindowsPosition(WindowsPosition {
                    display: Some(1),
                    offset_dip: Some(-48.)
                }))
            );
        }
    }

    #[test]
    fn imported_and_dragged_positions_use_the_center_in_dips_at_each_dpi() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for dip in [-48., -0.5, 0., 48., 115.] {
                for dpi in [96, 120, 144, 192] {
                    let mut state = DesktopState {
                        edge,
                        offset: -1.,
                        ..DesktopState::sample()
                    };
                    state.windows_position.offset_dip = Some(dip);
                    let panel = Panel::place(&state, WORK, dpi, false, 0);
                    let centered = f64::from(panel.travel(WORK)) / 2.;
                    let actual = if panel.vertical {
                        panel.bounds.y - WORK.y
                    } else {
                        panel.bounds.x - WORK.x
                    };
                    let wanted = centered + dip * f64::from(dpi) / 96.;
                    assert!((f64::from(actual) - wanted).abs() <= 0.5001);
                    let normalized = panel.offset(&state, WORK, dpi);
                    let position = panel.drag_position(WORK, dpi, Some(4), normalized);
                    assert_eq!(position.display, Some(4));
                    assert!((position.offset_dip.unwrap() - dip).abs() < 1e-8);
                    let offset = panel.drag_offset(WORK, panel.bounds.x + 7, panel.bounds.y + 7, 7);
                    state.windows_position = panel.drag_position(WORK, dpi, Some(4), offset);
                    let restored = Panel::place(&state, WORK, dpi, false, 0);
                    assert_eq!(restored.bounds, panel.bounds);
                }
            }
        }
    }

    #[test]
    fn edges_stay_in_signed_work_area_after_dpi_and_scale_changes() {
        for edge in [Edge::Left, Edge::Right, Edge::Bottom, Edge::Top] {
            for dpi in [96, 120, 144, 192, 240] {
                for size in [Size::Small, Size::Medium, Size::Large] {
                    for offset in [-2.0, -1.0, 0.0, 1.0, 2.0, f64::NAN] {
                        for expanded in [true, false] {
                            let state = DesktopState {
                                edge,
                                offset,
                                size,
                                ..DesktopState::sample()
                            };
                            let panel = Panel::place(&state, WORK, dpi, expanded, 0);
                            let b = panel.bounds;
                            assert!(WORK.contains(b.x, b.y));
                            assert!(WORK.contains(b.x + b.width - 1, b.y + b.height - 1));
                            match edge {
                                Edge::Left => assert_eq!(b.x, WORK.x),
                                Edge::Right => assert_eq!(b.x + b.width, WORK.x + WORK.width),
                                Edge::Top => assert_eq!(b.y, WORK.y),
                                Edge::Bottom => assert_eq!(b.y + b.height, WORK.y + WORK.height),
                            }
                            let area = panel.ring_area(0);
                            assert_eq!(panel.index(b.x + area.x + 1, b.y + area.y + 1), Some(0));
                            assert_eq!(panel.index(b.x - 1, b.y), None);
                            if expanded {
                                let label = panel.detail_area(0);
                                assert_eq!(
                                    panel.index(b.x + label.x + 1, b.y + label.y + 1),
                                    panel.vertical.then_some(0)
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn wheel_reaches_last_provider_and_resets_when_removed() {
        let mut state = DesktopState::sample();
        state.rings = vec![state.rings[0].clone(); 70];
        let mut panel = Panel::place(&state, WORK, 192, true, 0);
        for _ in 0..75 {
            panel = Panel::place(&state, WORK, 192, true, panel.next(true, state.rings.len()));
        }
        assert_eq!(panel.first + panel.count, 70);
        assert_eq!(panel.next(false, 70), panel.first - 1);
        state.rings.clear();
        let empty = Panel::place(&state, WORK, 192, true, panel.first);
        assert_eq!(empty.first, 0);
        assert_eq!(
            ring_action(&state, Some(0)),
            DesktopAction::OpenSection(Section::Providers)
        );
        assert!(panel_name(&state, empty, 0).contains("Connect"));
    }

    #[test]
    fn drag_restores_pick_point_and_handles_tiny_monitors() {
        for edge in [Edge::Top, Edge::Right] {
            let state = DesktopState {
                edge,
                ..DesktopState::sample()
            };
            let panel = Panel::place(&state, WORK, 144, false, 0);
            let p = panel.bounds;
            let mut shifted = panel;
            shifted.move_to(WORK, 1.0);
            assert_ne!(shifted.bounds, p);
            shifted.move_to(WORK, 0.0);
            assert_eq!(shifted.bounds, p);
            assert!(panel.drag_offset(WORK, p.x + 9, p.y + 9, 9).abs() < 0.002);
            assert_eq!(panel.drag_offset(WORK, -50_000, -50_000, 9), -1.0);
            assert_eq!(panel.drag_offset(WORK, 50_000, 50_000, 9), 1.0);
            let tiny = Area {
                x: -3,
                y: 70,
                width: 2,
                height: 2,
            };
            let panel = Panel::place(&state, tiny, 192, true, 0);
            assert_eq!(panel.bounds, tiny);
            assert_eq!(panel.drag_offset(tiny, 0, 0, 0), 0.0);
        }
    }

    #[test]
    fn accessible_name_uses_visible_semantics_and_drops_private_values() {
        let mut state = DesktopState::sample();
        let panel = Panel::place(&state, WORK, 96, false, 0);
        assert!(panel_name(&state, panel, 0).contains("Codex · 60% used"));
        assert_eq!(
            ring_action(&state, Some(0)),
            DesktopAction::SelectProvider("codex".into())
        );
        state.ko = true;
        state.remaining = true;
        state.privacy = true;
        state.rings[0].label = "private account".into();
        state.rings[0].detail = "private project".into();
        let label = panel_name(&state, panel, 0);
        assert!(!label.contains("private"));
        assert!(label.contains("40% 잔여"));
        state.rings[0].used_percent = Some(f64::NAN);
        assert!(!panel_name(&state, panel, 0).contains('%'));
        state.rings[0].used_percent = Some(120.0);
        assert_eq!(percent(&state.rings[0], true), Some(0.0));
        assert_eq!(percent(&state.rings[0], false), Some(120.0));
    }

    #[test]
    fn tray_buffers_keep_terminator_and_do_not_split_surrogates() {
        let mut target = [1; 5];
        write_wide(&mut target, "a\0b🧪c");
        assert_eq!(&target, wide("ab🧪").as_slice());
        write_wide(&mut target, "한도!🧪");
        assert_eq!(&target[..4], wide("한도!").as_slice());
        assert_eq!(target[4], 0);
        write_wide(&mut [], "unreachable");
    }

    #[test]
    fn icon_decoder_uses_valid_bounded_entries_only() {
        assert!(icon_image(ICON, 16).is_some());
        assert!(icon_image(ICON, 32).is_some());
        assert!(icon_image(&ICON[..10], 16).is_none());
        assert!(icon_image(&[0; 32], 16).is_none());
        assert!(icon_image(&[], 32).is_none());
    }

    #[test]
    fn expanded_controls_and_activity_stay_clickable_on_each_edge() {
        use coderim_presentation::Row;
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for controls in [Controls::Leading, Controls::Trailing, Controls::Automatic] {
                for dpi in [96, 120, 144, 192] {
                    let activity = (0..6)
                        .map(|i| Row {
                            title: format!("private title {i}"),
                            detail: format!("private detail {i}"),
                            action: Some(DesktopAction::Command(format!("open-{i}"))),
                        })
                        .collect();
                    let mut state = DesktopState {
                        edge,
                        controls,
                        activity,
                        ..DesktopState::sample()
                    };
                    let panel = Panel::place(&state, WORK, dpi, true, 0);
                    let b = panel.bounds;
                    let action = |area: Area| {
                        panel.action_at(
                            &state,
                            b.x + area.x + area.width / 2,
                            b.y + area.y + area.height / 2,
                            panel.first,
                        )
                    };
                    assert_eq!(panel.controls(false).count(), 3);
                    for (area, _, command) in panel.controls(false) {
                        assert_eq!(action(area), Some(command));
                        if controls == Controls::Leading {
                            assert_eq!(area.y, 0);
                        }
                        if controls == Controls::Trailing {
                            assert_eq!(area.y + area.height, b.height);
                        }
                    }
                    for i in 0..panel.count {
                        assert_eq!(
                            action(panel.ring_area(i)),
                            Some(ring_action(&state, Some(i)))
                        );
                    }
                    assert_eq!(panel.activity_count, 3);
                    for (i, row) in state.activity.iter().take(panel.activity_count).enumerate() {
                        assert_eq!(action(panel.activity_area(i)), row.action);
                    }
                    assert!(panel_name(&state, panel, 0).contains("private title"));
                    state.privacy = true;
                    let protected = Panel::place(&state, WORK, dpi, true, 0);
                    assert_eq!(protected.activity_count, 0);
                    assert!(!panel_name(&state, protected, 0).contains("private title"));
                }
            }
        }
    }

    #[test]
    fn warnings_follow_used_percent_even_for_remaining_labels() {
        let mut ring = DesktopState::sample().rings.remove(0);
        ring.used_percent = Some(49.99);
        let normal = accent(RingStyle::Usage, &ring);
        assert_eq!(normal, ring.color);
        ring.used_percent = Some(50.0);
        let near = accent(RingStyle::Usage, &ring);
        assert_eq!(near, [242, 255, 0]);
        ring.used_percent = Some(70.0);
        assert_eq!(accent(RingStyle::Usage, &ring), [255, 63, 0]);
        assert_ne!(normal, near);
        assert_ne!(near, accent(RingStyle::Usage, &ring));
        assert_eq!(accent(RingStyle::Fixed, &ring), ring.color);
    }
    #[test]
    fn expanded_preview_exposes_the_selected_plan_and_specific_account_shortcut() {
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            for dpi in [96, 120, 144, 192, 240] {
                for offset in [-1., 0., 1.] {
                    let mut state = DesktopState {
                        edge,
                        offset,
                        ..DesktopState::sample()
                    };
                    let mut other = state.rings[0].clone();
                    other.id = "third".into();
                    other.label = "Other".into();
                    other.details = (0..10).map(|i| format!("Hidden {i}")).collect();
                    state.rings.push(other);
                    let compact = Panel::place(&state, WORK, dpi, false, 0);
                    assert!(compact.preview(&state, 0).is_none());
                    assert!(!panel_name(&state, compact, 0).contains("Test plan"));
                    let panel = Panel::place(&state, WORK, dpi, true, 0);
                    let at = |area: Area, selected| {
                        panel.action_at(
                            &state,
                            panel.bounds.x + area.x + area.width / 2,
                            panel.bounds.y + area.y + area.height / 2,
                            selected,
                        )
                    };
                    let preview = panel.preview(&state, 0).unwrap();
                    assert_eq!(preview.button_title, "Accounts…");
                    assert_eq!(
                        at(preview.button, 0),
                        Some(DesktopAction::OpenAccounts("codex".into()))
                    );
                    let details = Some(DesktopAction::SelectProvider("codex".into()));
                    assert_eq!(at(preview.title_area, 0), details);
                    assert_eq!(preview.lines.len(), 3);
                    for (i, line) in preview.lines.iter().enumerate() {
                        assert!(panel_name(&state, panel, 0).contains(line));
                        assert_eq!(at(panel.preview_line(i), 0), details);
                    }
                    let selected = panel.preview(&state, 1).unwrap();
                    assert!(selected.title.contains("+4"));
                    assert_eq!(selected.button_title, "Settings…");
                    assert_eq!(
                        at(selected.button, 1),
                        Some(DesktopAction::OpenAccounts("third".into()))
                    );
                    assert!(!panel_name(&state, panel, 1).contains("Test plan"));
                    assert!(!panel_name(&state, panel, 1).contains("Hidden 6"));
                    state.privacy = true;
                    assert!(panel.preview(&state, 0).is_none());
                    assert!(!panel_name(&state, panel, 1).contains("Hidden 0"));
                    assert!(!panel_name(&state, panel, 0).contains("Test plan"));
                }
            }
        }
    }
}
