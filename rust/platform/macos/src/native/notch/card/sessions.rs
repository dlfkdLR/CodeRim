//! Preserve the engine's task order and hierarchy. Only measure the first
//! few rows until the user asks to see the full session list.
use super::*;
use coderim_presentation::notch::Session;

const PREVIEW_ROWS: usize = 3;
const FAMILY_TARGET: f64 = 20.;

impl Disclosure {
    pub(in crate::native::notch) fn toggle_family(&mut self, id: &str, reveal_all: bool) {
        if reveal_all {
            // A parent on the last preview row must reveal its children on
            // the first click even if they don't fit within the preview.
            self.all = true;
            self.folded.remove(id);
        } else if !self.folded.remove(id) {
            self.folded.insert(id.to_owned());
        }
    }
}

struct Row<'a> {
    session: &'a Session,
    parent: bool,
    collapsed: bool,
}

fn visible<'a>(items: &'a [Session], display: &Disclosure) -> (Vec<Row<'a>>, usize) {
    let mut rows = Vec::new();
    let mut hidden = None;
    let mut count = 0;
    for (i, session) in items.iter().enumerate() {
        if hidden.is_some_and(|depth| session.depth > depth) {
            continue;
        }
        let parent = items
            .get(i + 1)
            .is_some_and(|next| next.depth > session.depth);
        let collapsed = parent && display.folded.contains(&session.id);
        hidden = collapsed.then_some(session.depth);
        count += 1;
        if display.all || rows.len() < PREVIEW_ROWS {
            rows.push(Row {
                session,
                parent,
                collapsed,
            });
        }
    }
    (rows, count)
}

fn activity(items: &[Session], ko: bool) -> String {
    let mut working = 0;
    let mut waiting = 0;
    for s in items.iter().filter(|s| !s.remote) {
        match s.phase {
            SessionPhase::Working => working += 1,
            SessionPhase::Waiting => waiting += 1,
            SessionPhase::Idle | SessionPhase::Unknown => {}
        }
    }
    let mut parts = Vec::new();
    if waiting > 0 {
        parts.push(if ko {
            format!("입력 대기 {waiting}")
        } else {
            format!("{waiting} waiting")
        });
    }
    if working > 0 {
        parts.push(if ko {
            format!("작업 중 {working}")
        } else {
            format!("{working} working")
        });
    }
    parts.join(" · ")
}

fn more_label(more: usize, ko: bool) -> String {
    match (more, ko) {
        (0, _) => localized(ko, "세션 접기", "Show fewer sessions").into(),
        (_, true) => format!("세션 {more}개 더 보기"),
        (1, false) => "Show 1 more session".into(),
        (_, false) => format!("Show {more} more sessions"),
    }
}

/// Include the actual header, wrapped rows, disclosure, footer and padding
/// in each measurement. A short screen can still scroll to the first task.
fn fit_preview(
    total: usize,
    all: bool,
    budget: f64,
    mut layout: impl FnMut(usize) -> f64,
) -> usize {
    let mut rows = if all { total } else { total.min(PREVIEW_ROWS) };
    loop {
        let height = layout(rows);
        if all || rows <= 1 || height <= budget {
            return rows;
        }
        rows -= 1;
    }
}

impl Content {
    pub(super) fn sessions_and_footer(
        &mut self,
        items: &[Session],
        display: &Disclosure,
        budget: f64,
        ko: bool,
    ) {
        if items.is_empty() {
            self.footer(ko);
            return;
        }
        self.section();
        let width = self.interior(0.);
        let (rows, total) = visible(items, display);
        if !items[0].remote {
            let y = self.height;
            let title = localized(ko, "세션", "Sessions");
            let counts = activity(items, ko);
            self.split(title, &counts, PAD, width, self.secondary);
            let label = if counts.is_empty() {
                title.into()
            } else {
                format!("{title} · {counts}")
            };
            self.link(y, PAD, width, &label, Intent::Read("sessions".into()));
        }
        let start = (self.items.len(), self.links.len(), self.height);
        fit_preview(total, display.all, budget, |count| {
            self.items.truncate(start.0);
            self.links.truncate(start.1);
            self.height = start.2;
            for (i, row) in rows[..count].iter().enumerate() {
                if row.session.remote && (i == 0 || !rows[i - 1].session.remote) {
                    if i > 0 {
                        self.height += GAP;
                    }
                    let y = self.height;
                    let title = localized(ko, "원격 · 상태 미상", "Remote · Unknown");
                    self.line(title, PAD, width, self.font, 0.3, self.secondary);
                    self.link(y, PAD, width, title, Intent::Read("remote".into()));
                }
                let boundary =
                    !display.all && i + 1 == count && (total > count || count == PREVIEW_ROWS);
                self.session(row, boundary, ko);
            }
            if total > count || display.all {
                self.height += GAP;
                let y = self.height;
                let title = more_label(total - count, ko);
                self.line(&title, PAD, width - ARROW_SPACE, self.font, 0.24, 1.);
                self.arrow(
                    y,
                    if display.all {
                        "chevron.up"
                    } else {
                        "chevron.down"
                    },
                );
                self.link(y, PAD, width, &title, Intent::More);
            }
            self.footer(ko);
            self.height
        });
    }

    fn session(&mut self, row: &Row<'_>, boundary: bool, ko: bool) {
        self.height += GAP;
        let s = row.session;
        let y = self.height;
        let indent = (s.depth.min(5) as f64) * 10.;
        let pad = if row.parent || s.depth > 0 {
            FAMILY_TARGET + 2.
        } else {
            0.
        };
        let x = PAD + indent + pad;
        let width = self.interior(indent + pad);
        let title = if s.depth > 0 && !row.parent {
            format!("↳ {}", s.title)
        } else {
            s.title.clone()
        };
        let right = if s.action.is_some() { ARROW_SPACE } else { 0. };
        // A short completed task fits one 28pt target. Keep multi-line
        // details for live work, subtasks, remote rows and long names.
        if s.phase == SessionPhase::Idle && !row.parent && s.depth == 0 && !s.remote {
            self.height += 4.;
            if self.try_split(
                &title,
                &s.detail,
                x + 13.,
                width - right - 13.,
                self.secondary,
            ) {
                self.height += 4.;
                self.item(
                    Bounds::new(x + 1., (y + self.height - 7.) / 2., 7., 7.),
                    Kind::Status(s.phase),
                );
                if s.action.is_some() {
                    self.arrow(y, "arrow.up.right");
                }
                self.session_link(s, y, x, width);
                return;
            }
            self.height = y;
        }
        self.line(&title, x, width - right, self.font, 0.23, 1.);
        let icon_y = y + (self.font * 1.25 - 10.) / 2.;
        if s.action.is_some() {
            self.item(
                Bounds::new(self.width - PAD - 10., icon_y, 10., 10.),
                Kind::Icon("arrow.up.right"),
            );
        }
        if !s.detail.is_empty() {
            self.height += 2.;
            let mut status = 0.;
            if s.phase != SessionPhase::Unknown {
                status = 13.;
                self.item(
                    Bounds::new(x + 1., self.height + (self.font * 1.25 - 7.) / 2., 7., 7.),
                    Kind::Status(s.phase),
                );
            }
            self.line(
                &s.detail,
                x + status,
                width - status,
                self.font,
                0.,
                self.secondary,
            );
        }
        if row.parent {
            let collapsed = row.collapsed || boundary;
            let label = if collapsed {
                localized(ko, "하위 작업 펼치기", "Expand subtasks")
            } else {
                localized(ko, "하위 작업 접기", "Collapse subtasks")
            };
            self.item(
                Bounds::new(PAD + indent + 5., icon_y, 10., 10.),
                Kind::Icon(if collapsed {
                    "chevron.right"
                } else {
                    "chevron.down"
                }),
            );
            self.link(
                y,
                PAD + indent,
                FAMILY_TARGET,
                &format!("{label} · {}", s.title),
                Intent::Family {
                    id: s.id.clone(),
                    reveal_all: boundary,
                },
            );
        }
        self.session_link(s, y, x, width);
    }

    fn session_link(&mut self, s: &Session, y: f64, x: f64, width: f64) {
        let action = s
            .action
            .clone()
            .map(Intent::Send)
            .unwrap_or_else(|| Intent::Read(s.id.clone()));
        self.link(y, x, width, &format!("{} · {}", s.title, s.detail), action);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(id: &str, depth: usize, phase: SessionPhase) -> Session {
        Session {
            id: id.into(),
            depth,
            phase,
            ..Default::default()
        }
    }

    #[test]
    fn folded_rows_keep_their_activity_without_inflating_the_more_count() {
        use SessionPhase::*;
        let items = [
            session("missing parent", 0, Unknown),
            session("child", 1, Working),
            session("task", 2, Waiting),
            session("next", 0, Idle),
            session("end", 0, Unknown),
            Session {
                remote: true,
                ..session("remote", 0, Waiting)
            },
        ];
        assert_eq!(activity(&items, false), "1 waiting · 1 working");
        assert_eq!(activity(&items, true), "입력 대기 1 · 작업 중 1");
        assert_eq!(activity(&items[3..], true), "");
        let mut display = Disclosure::default();
        display.toggle_family("missing parent", false);
        let (rows, total) = visible(&items, &display);
        assert_eq!(total, 4);
        assert!(rows[0].collapsed && rows[0].parent);
        assert_eq!(rows[1].session.id, "next");
        assert_eq!(more_label(total - rows.len(), false), "Show 1 more session");
        display.toggle_family("missing parent", true);
        let (rows, total) = visible(&items, &display);
        assert_eq!(total, items.len());
        assert_eq!(rows.len(), items.len());
        assert_eq!(rows[2].session.id, "task");
        assert!(rows.last().unwrap().session.remote);
    }

    #[test]
    fn preview_boundary_parent_opens_with_its_children_in_one_step() {
        use SessionPhase::*;
        let items = [
            session("a", 0, Working),
            session("b", 0, Working),
            session("c", 0, Working),
            session("child", 1, Idle),
        ];
        let mut display = Disclosure::default();
        let (rows, count) = visible(&items, &display);
        assert_eq!(count, 4);
        assert_eq!(rows.len(), 3);
        assert!(rows.last().unwrap().parent);
        display.toggle_family("c", true);
        assert_eq!(visible(&items, &display).0.len(), 4);
        display.toggle_family("c", false);
        assert_eq!(visible(&items, &display).0.len(), 3);
        display.toggle_family("c", false);
        assert_eq!(visible(&items, &display).0.len(), 4);
    }

    #[test]
    fn row_budget_respects_one_ulp_and_invalid_inputs() {
        let mut cases = 0;
        for windows in [0, 1, 2, 4, 10] {
            for groups in [0, 1, 2, 5] {
                for flags in 0_u32..8 {
                    let font = BODY_FONT * (1. + f64::from(flags % 3) * 0.25);
                    let used = 2. * PAD
                        + f64::from(windows * 2 + groups) * font
                        + f64::from(flags.count_ones()) * GAP;
                    let height = |n: usize| used + 62. + n as f64 * (2.6 * font + GAP);
                    for n in 1..=12 {
                        let threshold = height(n);
                        for (budget, cap) in [
                            (threshold.next_down(), n - 1),
                            (threshold, n),
                            (threshold.next_up(), n),
                        ] {
                            assert_eq!(
                                fit_preview(12, false, budget, height),
                                cap.clamp(1, PREVIEW_ROWS)
                            );
                            assert_eq!(fit_preview(12, true, budget, height), 12);
                            cases += 1;
                        }
                    }
                    for (budget, cap) in [
                        (-1., 1),
                        (0., 1),
                        (f64::NAN, 1),
                        (f64::INFINITY, PREVIEW_ROWS),
                    ] {
                        assert_eq!(fit_preview(12, false, budget, height), cap);
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 6400);
    }
}
