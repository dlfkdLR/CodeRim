use super::*;
use crate::native::{button::IntervalKey, chart::Plot};
use objc2::rc::Weak;
use objc2_app_kit::{NSControl, NSResponder};
use std::cell::RefCell;

/// Keep destinations and the origin of Back navigation in memory only. The
/// search string stays in the engine.
#[derive(Default)]
pub(super) struct Navigation {
    origin: RefCell<Option<Origin>>,
    search_focus: RefCell<Option<DesktopAction>>,
    general: RefCell<Option<GeneralOrigin>>,
    cancel_general: Cell<bool>,
    usage: RefCell<std::collections::VecDeque<UsageOrigin>>,
    deferred: RefCell<Option<Pending>>,
}
#[derive(Clone)]
struct UsageOrigin {
    destination: u64,
    top: f64,
    focus: Option<DesktopAction>,
    rank: Option<u64>,
    interval: Option<IntervalOrigin>,
}
#[derive(Clone)]
struct IntervalOrigin {
    key: IntervalKey,
    offset: f64,
    revision: u64,
}
struct Pending {
    origin: UsageOrigin,
    loading: Option<LoadingPosition>,
}
struct LoadingPosition {
    responder: Option<Weak<NSResponder>>,
    top: f64,
}
impl LoadingPosition {
    fn moved(&self, settings: &Settings) -> bool {
        if (self.top - settings.scroll.documentVisibleRect().origin.y).abs() > 0.5 {
            return true;
        }
        match (&self.responder, settings.window.firstResponder()) {
            (Some(saved), Some(current)) => saved.load().is_none_or(|old| old != current),
            (None, None) => false,
            _ => true,
        }
    }
}
struct Origin {
    section: Section,
    action: DesktopAction,
    offset: f64,
    top: f64,
    refocus: bool,
}
struct GeneralOrigin {
    top: f64,
    anchor: Option<(DesktopAction, f64)>,
}

pub(super) struct Position {
    pub top: f64,
    pub focus: Option<Retained<NSControl>>,
}

fn intent(page: &NSView, control: &NSControl) -> Option<DesktopAction> {
    if let Some(button) = control.downcast_ref::<Button>() {
        button.settings_action()
    } else {
        page.downcast_ref::<Document>()?.action(control)
    }
}

fn control(page: &NSView, action: &DesktopAction) -> Option<Retained<NSControl>> {
    page.subviews()
        .iter()
        .filter_map(|v| v.downcast::<NSControl>().ok())
        .find(|c| intent(page, c).as_ref() == Some(action))
}

fn button(view: &NSView, action: &DesktopAction) -> Option<Retained<Button>> {
    view.subviews()
        .iter()
        .filter_map(|v| v.downcast::<Button>().ok())
        .find(|b| b.sends(action))
}

// Different charts can issue the very same bucket command. Only restore
// within the matching data scope, chart style and unit.
fn interval_position(
    page: &NSView,
    origin: &IntervalOrigin,
    action: &DesktopAction,
) -> Option<Position> {
    page.subviews()
        .iter()
        .filter_map(|v| v.downcast::<Plot>().ok())
        .find_map(|plot| {
            let target = button(&plot, action)?;
            (target.interval_key() == Some(origin.key)).then(|| Position {
                top: plot.frame().origin.y - origin.offset,
                focus: Some(target.into_super().into_super()),
            })
        })
}

fn ranks(
    page: &coderim_presentation::usage::UsagePage,
) -> impl Iterator<Item = &coderim_presentation::usage::Rank> {
    use coderim_presentation::usage::Item;
    page.sections
        .iter()
        .flat_map(|s| &s.content)
        .filter_map(|item| match item {
            Item::Ranking(rows) => Some(rows.iter()),
            _ => None,
        })
        .flatten()
}

fn row_actions(row: &coderim_presentation::usage::Rank) -> impl Iterator<Item = &DesktopAction> {
    use coderim_presentation::usage::Item;
    row.action.iter().chain(
        row.detail
            .iter()
            .filter_map(|item| match item {
                Item::Links(links) => Some(links.iter().map(|link| &link.action)),
                _ => None,
            })
            .flatten(),
    )
}

// Re-bind to the current report's command. Never replay an actionable stale
// index. A missing child falls back to its own parent row when possible.
fn restore_action(
    page: &coderim_presentation::usage::UsagePage,
    origin: UsageOrigin,
) -> Option<DesktopAction> {
    let action = origin.focus?;
    let Some(id) = origin.rank else {
        return Some(action);
    };
    let row = ranks(page).find(|r| r.identity == id)?;
    let DesktopAction::Command(target) = &action else {
        return row.action.clone();
    };
    let verb = target.split('/').nth(1)?;
    if matches!(verb, "pick" | "expand" | "parent") {
        return row_actions(row).find(|candidate|matches!(candidate,DesktopAction::Command(key) if key.split('/').nth(1)==Some(verb))).cloned()
            .or_else(||row.action.clone());
    }
    Some(action)
}

impl Settings {
    pub(in super::super) fn note_search_cancel(&self) {
        if self.editing_allowed()
            && self.search.stringValue().length() > 0
            && self
                .search_context
                .get()
                .is_some_and(|(section, _, _)| section == Section::General)
        {
            self.navigation.cancel_general.set(true);
        }
    }

    pub(super) fn capture_search_focus(&self) {
        if self.search.currentEditor().is_none() {
            let target = self
                .window
                .firstResponder()
                .and_then(|r| r.downcast::<NSControl>().ok())
                .filter(|c| c.isDescendantOf(&self.scroll) && c.visibleRect().size.height > 0.)
                .and_then(|c| {
                    if self
                        .search_context
                        .get()
                        .is_some_and(|(section, _, _)| section == Section::General)
                    {
                        intent(&*self.scroll.documentView()?, &c)
                    } else {
                        c.downcast_ref::<Button>()?.navigation_action()
                    }
                });
            self.navigation.search_focus.replace(target);
        }
    }

    pub(in super::super) fn transition(&self, from: &DesktopState, to: &DesktopState) -> bool {
        let same_section = from.section == to.section;
        // A filtered provider detail has its own Back origin. Keep the
        // original General position until the user clears the entire query.
        let general = same_section && to.section == Section::General;
        if general && from.search.is_empty() && !to.search.is_empty() {
            let top = self.scroll.documentVisibleRect().origin.y;
            let anchor = self.navigation.search_focus.take().and_then(|action| {
                let target = control(&*self.scroll.documentView()?, &action)?;
                Some((action, target.frame().origin.y - top))
            });
            self.navigation
                .general
                .replace(Some(GeneralOrigin { top, anchor }));
        }
        let usage = &self.navigation.usage;
        if !same_section
            || to.section != Section::Usage
            || from.usage.as_ref().map(|p| p.navigation_epoch)
                != to.usage.as_ref().map(|p| p.navigation_epoch)
        {
            usage.borrow_mut().clear();
            if !general || self.search.currentEditor().is_none() {
                self.navigation.search_focus.take();
            }
            self.navigation.deferred.take();
        } else if let (Some(previous), Some(next)) = (&from.usage, &to.usage)
            && (previous.destination != next.destination || (!previous.busy && next.busy))
        {
            let mut positions = usage.borrow_mut();
            positions.retain(|p| next.origins.contains(&p.destination));
            if !previous.busy && next.origins.contains(&previous.destination) {
                let top = self.scroll.documentVisibleRect().origin.y;
                let focused = self
                    .window
                    .firstResponder()
                    .and_then(|v| v.downcast::<Button>().ok());
                let interval = focused.as_ref().and_then(|b| {
                    let key = b.interval_key()?;
                    let plot = b.plot()?;
                    Some(IntervalOrigin {
                        key,
                        offset: plot.frame().origin.y - top,
                        revision: from.task_revision,
                    })
                });
                let focus = focused.and_then(|b| b.navigation_action()).or_else(|| {
                    if from.search.is_empty() && !to.search.is_empty() {
                        self.navigation.search_focus.take()
                    } else {
                        None
                    }
                });
                positions.retain(|p| p.destination != previous.destination);
                positions.push_back(UsageOrigin {
                    destination: previous.destination,
                    top,
                    rank: focus.as_ref().and_then(|action| {
                        ranks(previous)
                            .find(|row| row_actions(row).any(|a| a == action))
                            .map(|r| r.identity)
                    }),
                    focus,
                    interval,
                });
            }
            self.navigation.deferred.replace(
                positions
                    .iter()
                    .find(|p| p.destination == next.destination)
                    .cloned()
                    .map(|origin| Pending {
                        origin,
                        loading: None,
                    }),
            );
        }
        let selected = from.selected_provider != to.selected_provider;
        // Provider details have several entry points, including a filtered
        // General search and the account-history link on the Usage overview.
        let enters = to.section == Section::Providers
            && to.selected_provider.is_some()
            && from.selected_provider.is_none()
            && to.settings_back() == Some(DesktopAction::OpenSection(from.section));
        let returns = from.section == Section::Providers
            && from.selected_provider.is_some()
            && to.selected_provider.is_none()
            && from.settings_back() == Some(DesktopAction::OpenSection(to.section));
        if !same_section && !enters && !returns {
            self.navigation.general.take();
            self.navigation.cancel_general.set(false);
        }
        if enters {
            let top = self.scroll.documentVisibleRect().origin.y;
            let origin = to.selected_provider.as_ref().and_then(|id| {
                let page = self.scroll.documentView()?;
                let focused = self
                    .window
                    .firstResponder()
                    .and_then(|r| r.downcast::<Button>().ok());
                let select = DesktopAction::SelectProvider(id.clone());
                let history = DesktopAction::Command("overview-history/setup".into());
                let picker = DesktopAction::Command("provider-picker".into());
                let mut candidates = vec![select];
                if from.section == Section::Usage && id == "codex" {
                    candidates.push(history);
                }
                if from.section == Section::Providers {
                    candidates.push(picker);
                }
                let focused = focused
                    .filter(|b| b.isDescendantOf(&page) && candidates.iter().any(|a| b.sends(a)));
                let refocus = focused.is_some();
                let row = focused.or_else(|| candidates.iter().find_map(|a| button(&page, a)))?;
                Some(Origin {
                    section: from.section,
                    action: row.navigation_action()?,
                    top,
                    offset: row.frame().origin.y - top,
                    refocus,
                })
            });
            self.navigation.origin.replace(origin);
        } else if !returns && !same_section {
            self.navigation.origin.take();
        }
        !same_section
            || selected
            || from.search != to.search
            || from.reviewing != to.reviewing
            || from.usage.as_ref().map(|u| u.destination)
                != to.usage.as_ref().map(|u| u.destination)
    }

    // Record the actual, possibly clamped viewport after installing a loading
    // page. Its shorter document can move the scroll position on its own.
    pub(super) fn remember_loading_position(&self) {
        if let Some(pending) = self.navigation.deferred.borrow_mut().as_mut()
            && pending.origin.interval.is_some()
        {
            pending.loading = Some(LoadingPosition {
                top: self.scroll.documentVisibleRect().origin.y,
                responder: self.window.firstResponder().as_deref().map(Weak::new),
            });
        }
    }

    // Sample the responder before layout detaches the old sidebar and
    // toolbar controls. AppKit can then return focus to the window itself.
    pub(super) fn moved_during_load(&self) -> bool {
        self.navigation
            .deferred
            .borrow()
            .as_ref()
            .and_then(|pending| pending.loading.as_ref())
            .is_some_and(|saved| saved.moved(self))
    }

    pub(super) fn position(
        &self,
        model: &DesktopState,
        reset: bool,
        top: f64,
        page: &NSView,
        moved_during_load: bool,
    ) -> Position {
        if let Some(usage) = &model.usage
            && let Some(pending) = self.navigation.deferred.take()
            && usage.destination == pending.origin.destination
        {
            if moved_during_load {
                self.navigation
                    .usage
                    .borrow_mut()
                    .retain(|p| p.destination != usage.destination);
                return Position { top, focus: None };
            }
            if usage.busy {
                self.navigation.deferred.replace(Some(pending));
            } else {
                let origin = pending.origin;
                if let Some(interval) = origin.interval {
                    return origin
                        .focus
                        .as_ref()
                        .filter(|_| interval.revision == model.task_revision)
                        .and_then(|a| interval_position(page, &interval, a))
                        .unwrap_or(Position { top, focus: None });
                }
                let top = origin.top;
                let focus = restore_action(usage, origin)
                    .and_then(|a| button(page, &a))
                    .map(|b| b.into_super().into_super());
                return Position { top, focus };
            }
        }
        if reset
            && model.selected_provider.is_none()
            && let Some(origin) = self.navigation.origin.take()
            && origin.section == model.section
        {
            let row = button(page, &origin.action);
            let refocus = origin.refocus || row.is_none();
            let row =
                row.or_else(|| button(page, &DesktopAction::Command("provider-picker".into())));
            return Position {
                top: row
                    .as_ref()
                    .map_or(origin.top, |v| (v.frame().origin.y - origin.offset).max(0.)),
                focus: row.filter(|_| refocus).map(|b| b.into_super().into_super()),
            };
        }
        if reset
            && model.section == Section::General
            && model.search.is_empty()
            && let Some(origin) = self.navigation.general.take()
        {
            if self.navigation.cancel_general.replace(false) {
                self.end_search();
            }
            if let Some((action, offset)) = origin.anchor
                && let Some(target) = control(page, &action)
            {
                return Position {
                    top: (target.frame().origin.y - offset).max(0.),
                    // Keep editing when the user simply deletes the last character.
                    focus: self.search.currentEditor().is_none().then_some(target),
                };
            }
            return Position {
                top: origin.top,
                focus: None,
            };
        }
        if reset || top <= 0. {
            return Position {
                top: 0.,
                focus: None,
            };
        }
        // Anchor the first visible control, including switches, segmented
        // choices and popup menus. Anchoring to a button farther down moves
        // the edited switch offscreen when it reveals a group beneath it.
        let anchored = self
            .scroll
            .documentView()
            .and_then(|old| {
                let anchor = old
                    .subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
                    .filter(|v| {
                        v.visibleRect().size.height > 0.
                            && (v.downcast_ref::<Button>().is_some()
                                || v.action() == Some(sel!(codeRimSetting:)))
                    })
                    .min_by(|a, b| a.frame().origin.y.total_cmp(&b.frame().origin.y))?;
                let y = if let Some(old_button) = anchor.downcast_ref::<Button>() {
                    replacement(page, old_button)?.frame().origin.y
                } else {
                    let intent = old.downcast_ref::<Document>()?.action(&anchor)?;
                    let document = page.downcast_ref::<Document>()?;
                    page.subviews()
                        .iter()
                        .filter_map(|v| v.downcast::<objc2_app_kit::NSControl>().ok())
                        .find(|v| document.action(v).as_ref() == Some(&intent))?
                        .frame()
                        .origin
                        .y
                };
                Some(top + y - anchor.frame().origin.y)
            })
            .unwrap_or(top);
        Position {
            top: anchored,
            focus: None,
        }
    }
}
