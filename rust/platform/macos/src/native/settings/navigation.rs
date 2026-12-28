use super::*;
use std::cell::RefCell;

/// Keep destinations and the origin of Back navigation in memory only. The
/// search string stays in the engine and is discarded on privacy changes.
#[derive(Default)]
pub(super) struct Navigation {
    origin: RefCell<Option<Origin>>,
    search_focus: RefCell<Option<DesktopAction>>,
    usage: RefCell<std::collections::VecDeque<UsageOrigin>>,
    deferred: Cell<Option<UsageOrigin>>,
}
#[derive(Clone)]
struct UsageOrigin {
    destination: u64,
    top: f64,
    focus: Option<DesktopAction>,
    rank: Option<u64>,
}
struct Origin {
    section: Section,
    provider: String,
    offset: f64,
    top: f64,
    refocus: bool,
}
pub(super) struct Position {
    pub top: f64,
    pub focus: Option<Retained<Button>>,
}

fn button(view: &NSView, action: &DesktopAction) -> Option<Retained<Button>> {
    view.subviews()
        .iter()
        .filter_map(|v| v.downcast::<Button>().ok())
        .find(|b| b.sends(action))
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
    pub(super) fn capture_search_focus(&self) {
        if self.search.currentEditor().is_none() {
            self.navigation.search_focus.replace(
                self.window
                    .firstResponder()
                    .and_then(|r| r.downcast::<Button>().ok())
                    .filter(|b| b.isDescendantOf(&self.scroll))
                    .and_then(|b| b.navigation_action()),
            );
        }
    }

    pub(in super::super) fn transition(&self, from: &DesktopState, to: &DesktopState) -> bool {
        let same_section = from.section == to.section;
        let usage = &self.navigation.usage;
        if !same_section
            || from.privacy != to.privacy
            || to.section != Section::Usage
            || from.usage.as_ref().map(|p| p.navigation_epoch)
                != to.usage.as_ref().map(|p| p.navigation_epoch)
        {
            usage.borrow_mut().clear();
            self.navigation.search_focus.take();
            self.navigation.deferred.set(None);
        } else if let (Some(previous), Some(next)) = (&from.usage, &to.usage)
            && (previous.destination != next.destination || (!previous.busy && next.busy))
        {
            let mut positions = usage.borrow_mut();
            positions.retain(|p| next.origins.contains(&p.destination));
            if !previous.busy && next.origins.contains(&previous.destination) {
                let top = self.scroll.documentVisibleRect().origin.y;
                let focus = self
                    .window
                    .firstResponder()
                    .and_then(|v| v.downcast::<Button>().ok())
                    .and_then(|b| b.navigation_action())
                    .or_else(|| {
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
                });
            }
            self.navigation.deferred.set(
                positions
                    .iter()
                    .find(|p| p.destination == next.destination)
                    .cloned(),
            );
        }
        let providers = same_section && to.section == Section::Providers;
        let selected = from.selected_provider != to.selected_provider;
        let enter_notch = from.section == Section::Notch
            && to.section == Section::Providers
            && to.selected_provider.as_deref() == Some("ollama");
        let back_notch = to.section == Section::Notch
            && from.section == Section::Providers
            && from.selected_provider.as_deref() == Some("ollama");
        if from.privacy != to.privacy || !(providers || enter_notch || back_notch) {
            self.navigation.origin.take();
        } else if enter_notch || (selected && from.selected_provider.is_none()) {
            let top = self.scroll.documentVisibleRect().origin.y;
            let origin = to.selected_provider.as_ref().and_then(|id| {
                let page = self.scroll.documentView()?;
                let row = button(&page, &DesktopAction::SelectProvider(id.clone()))
                    .or_else(|| button(&page, &DesktopAction::Command("provider-picker".into())))?;
                let refocus = self
                    .window
                    .firstResponder()
                    .is_some_and(|v| v.downcast::<Button>().is_ok_and(|b| b.same_control(&row)));
                Some(Origin {
                    section: from.section,
                    provider: id.clone(),
                    top,
                    offset: row.frame().origin.y - top,
                    refocus,
                })
            });
            self.navigation.origin.replace(origin);
        }
        !same_section
            || selected
            || from.privacy != to.privacy
            || from.search != to.search
            || from.reviewing != to.reviewing
            || from.usage.as_ref().map(|u| u.destination)
                != to.usage.as_ref().map(|u| u.destination)
    }

    pub(super) fn position(
        &self,
        model: &DesktopState,
        reset: bool,
        top: f64,
        page: &NSView,
    ) -> Position {
        if let Some(usage) = &model.usage
            && !usage.busy
            && let Some(origin) = self.navigation.deferred.take()
            && usage.destination == origin.destination
        {
            let top = origin.top;
            let focus = restore_action(usage, origin).and_then(|a| button(page, &a));
            return Position { top, focus };
        }
        if reset
            && matches!(model.section, Section::Providers | Section::Notch)
            && model.selected_provider.is_none()
            && let Some(origin) = self.navigation.origin.take()
            && origin.section == model.section
        {
            let row = button(page, &DesktopAction::SelectProvider(origin.provider));
            let refocus = origin.refocus || row.is_none();
            let row =
                row.or_else(|| button(page, &DesktopAction::Command("provider-picker".into())));
            return Position {
                top: row
                    .as_ref()
                    .map_or(origin.top, |v| (v.frame().origin.y - origin.offset).max(0.)),
                focus: row.filter(|_| refocus),
            };
        }
        if reset || top <= 0. {
            return Position {
                top: 0.,
                focus: None,
            };
        }
        // Anchor the first visible control when font metrics or window width
        // change. Do not pull a distant focused button back into the viewport.
        let anchor = self.scroll.documentView().and_then(|old| {
            old.subviews()
                .iter()
                .filter_map(|v| v.downcast::<Button>().ok())
                .filter(|b| b.visibleRect().size.height > 0.)
                .min_by(|a, b| a.frame().origin.y.total_cmp(&b.frame().origin.y))
        });
        let anchored = anchor
            .and_then(|old| {
                replacement(page, &old).map(|new| top + new.frame().origin.y - old.frame().origin.y)
            })
            .unwrap_or(top);
        Position {
            top: anchored,
            focus: None,
        }
    }
}
