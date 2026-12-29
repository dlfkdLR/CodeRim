use super::*;
use objc2::runtime::Bool;
use objc2_app_kit::NSAccessibilityCustomAction;

pub(super) struct Hot {
    pub(super) button: Retained<Button>,
    pub(super) area: Area,
    pub(super) intent: Intent,
    owner: Option<String>,
    title: String,
    navigation: Cell<Option<NavigationState>>,
}
impl Hot {
    fn position(&self, d: &Drawing, assisted: bool) {
        let area = d.bounds_for(self.area);
        if let Some(frame) = area {
            let rect: NSRect = frame.into();
            if self.button.frame() != rect {
                self.button.setFrame(rect);
            }
        }
        if self.button.isHidden() == area.is_some() {
            self.button.setHidden(area.is_none());
        }
        // Pointer and VoiceOver scrolling can change the available actions
        // without changing the ring's title. Reuse the blocks between edges.
        if let Area::Ring(index) = self.area {
            let ring = d.cells.get(index).map(|c| &c.ring);
            let card = d.card.as_ref().filter(|card| card.presented());
            let state = NavigationState {
                first: d.layout.first,
                ko: d.ko,
                pages: [false, true].map(|forward| d.layout.page(forward, d.total).is_some()),
                scroll: card
                    .zip(ring)
                    .map_or([false; 2], |(card, r)| card.scroll_directions(&r.id)),
                dismiss: assisted && card.is_none_or(|c| ring.is_some_and(|r| c.id == r.id)),
            };
            if self.navigation.replace(Some(state)) != Some(state) {
                custom_actions(&self.button, state, ring);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct NavigationState {
    first: usize,
    ko: bool,
    pages: [bool; 2],
    scroll: [bool; 2],
    dismiss: bool,
}

#[derive(Clone, Copy)]
enum Navigation {
    Page(bool),
    Inspect,
    Dismiss,
    Scroll(bool),
}

fn custom_actions(button: &Button, state: NavigationState, ring: Option<&Ring>) {
    let NavigationState {
        first,
        ko,
        pages,
        scroll,
        dismiss,
    } = state;
    let mut actions = Vec::new();
    let mut add = |name: &str, action: Navigation| {
        let owner = ring.map(|r| (r.id.clone(), r.card.scope));
        let sender = objc2::rc::Weak::new(button);
        let block = RcBlock::new(move || {
            let mut handled = false;
            active(|s| {
                let model = s.model.borrow();
                let n = &s.notch;
                let Some(button) = sender.load() else { return };
                if !n.available(&model)
                    || n.popup.borrow().is_some()
                    || button.isHiddenOrHasHiddenAncestor()
                    || !n
                        .targets
                        .borrow()
                        .iter()
                        .any(|h| std::ptr::eq(&*h.button, &*button))
                {
                    return;
                }
                let Some(layout) = n.layout().filter(|l| l.open && l.first == first) else {
                    return;
                };
                let id = match &owner {
                    Some((id, scope))
                        if model
                            .rings
                            .iter()
                            .skip(first)
                            .take(layout.count)
                            .any(|r| &r.id == id && r.card.scope == *scope) =>
                    {
                        id.as_str()
                    }
                    None if model.rings.is_empty() => "",
                    _ => return,
                };
                match action {
                    Navigation::Page(forward) => {
                        if layout.page(forward, model.rings.len()).is_none() {
                            return;
                        }
                        n.assist(true);
                        n.page_by(forward, &model);
                    }
                    Navigation::Inspect => {
                        n.assist(true);
                        n.choice.replace(Some(id.to_owned()));
                        n.render(&model);
                    }
                    Navigation::Dismiss => {
                        if !n.assisted.get()
                            || n.choice
                                .borrow()
                                .as_deref()
                                .is_some_and(|current| current != id)
                        {
                            return;
                        }
                        n.assist(false);
                        n.forget_card();
                        n.render(&model);
                    }
                    Navigation::Scroll(forward) => {
                        if !n.scroll_card(id, forward, &model) {
                            return;
                        }
                        n.assist(true);
                    }
                }
                handled = true;
            });
            Bool::new(handled)
        });
        actions.push(NSAccessibilityCustomAction::initWithName_handler(
            NSAccessibilityCustomAction::alloc(),
            &NSString::from_str(name),
            Some(&block),
        ));
    };
    for forward in [false, true] {
        if pages[usize::from(forward)] {
            add(menu::page_title(forward, ko), Navigation::Page(forward));
        }
    }
    if ring.is_some() {
        add(
            localized(ko, "세부 정보 표시", "Show details"),
            Navigation::Inspect,
        );
    }
    if scroll[0] {
        add(
            localized(ko, "카드 위로 스크롤", "Scroll card up"),
            Navigation::Scroll(false),
        );
    }
    if scroll[1] {
        add(
            localized(ko, "카드 아래로 스크롤", "Scroll card down"),
            Navigation::Scroll(true),
        );
    }
    if dismiss {
        add(localized(ko, "닫기", "Dismiss"), Navigation::Dismiss);
    }
    let actions = NSArray::from_retained_slice(&actions);
    button.setAccessibilityCustomActions(Some(&actions));
}

impl Notch {
    fn scroll_card(&self, id: &str, forward: bool, model: &DesktopState) -> bool {
        let frame = {
            let mut state = self.surface.ivars().borrow_mut();
            let Some(d) = state.as_mut() else {
                return false;
            };
            let Some(card) = d.card.as_mut().filter(|c| c.presented() && c.id == id) else {
                return false;
            };
            let frame = card.frame(d.layout, d.time).body;
            if !card.scroll_by(frame.height * if forward { 0.8 } else { -0.8 }) {
                return false;
            }
            frame
        };
        self.position_targets();
        if self.hit.get().card {
            self.inspect_frame(model);
        }
        self.surface.setNeedsDisplayInRect(frame.into());
        self.start_frames();
        true
    }
    pub(super) fn sync_targets(&self, model: &DesktopState) {
        let mut old = self.targets.take();
        let mut next = Vec::new();
        let state = self.surface.ivars().borrow();
        let Some(d) = state.as_ref() else {
            return;
        };
        let p = d.layout;
        let ko = model.ko;
        let mut target = |area: Area, intent: Intent, title: String| {
            let owner = match area {
                Area::Card(_) => d.card.as_ref().map(|c| c.id.as_str()),
                _ => None,
            };
            let mut hot = if let Some(i) = old
                .iter()
                .position(|h| h.intent == intent && h.area == area && h.owner.as_deref() == owner)
            {
                old.swap_remove(i)
            } else {
                let button = Button::new(
                    self.surface.mtm(),
                    "",
                    NSRect::ZERO,
                    Click::Notch(area, intent.clone()),
                    true,
                );
                button.overlay();
                if matches!(intent, Intent::Read(_)) {
                    button.setAccessibilityRole(Some(ns_string!("AXStaticText")));
                    button.setEnabled(false);
                }
                Hot {
                    button,
                    area,
                    intent,
                    owner: owner.map(str::to_owned),
                    title: String::new(),
                    navigation: Cell::new(None),
                }
            };
            if hot.title != title {
                let value = NSString::from_str(&title);
                hot.button.setAccessibilityLabel(Some(&value));
                if matches!(area, Area::Card(_) | Area::Ring(_)) {
                    hot.button.setToolTip(Some(&value));
                }
                if let Area::Ring(index) = area
                    && let Some(cell) = d.cells.get(index)
                {
                    let name = NSString::from_str(&format!("notch.ring.{}", cell.ring.id));
                    hot.button.setAccessibilityIdentifier(Some(&name));
                }
                hot.title = title;
            }
            hot.position(d, self.assisted.get());
            if d.access.reduce {
                hot.button.stop_feedback();
            }
            next.push(hot);
        };
        if !p.open {
            target(
                Area::Handle,
                Intent::Handle,
                localized(ko, "노치 펼치기", "Expand notch").into(),
            );
        } else {
            if d.cells.is_empty() {
                target(
                    Area::Ring(0),
                    Intent::Send(DesktopAction::OpenSection(Section::Providers)),
                    localized(ko, "제공업체 추가", "Add a provider").into(),
                );
            }
            for (i, c) in d.cells.iter().enumerate() {
                let r = &c.ring;
                let mut label = ring_text(r, model.remaining, ko);
                if let Some(today) = r.card.accessible_today() {
                    label.push_str(&format!(
                        " · {} · {today}",
                        localized(ko, "오늘 토큰 · 이 Mac", "Today’s tokens · This Mac")
                    ));
                }
                if r.card.refreshing {
                    label.push_str(localized(ko, " · 새로고침 중", " · Refreshing"));
                }
                if d.total > p.count {
                    label.push_str(&format!(" · {}", menu::range(p, d.total, ko)));
                }
                target(
                    Area::Ring(i),
                    Intent::Ring(r.id.clone(), r.card.scope),
                    label,
                );
            }
            target(
                Area::Orb,
                Intent::Settings,
                localized(ko, "노치 설정", "Notch settings").into(),
            );
            if d.controls {
                target(
                    Area::Account,
                    Intent::Accounts,
                    localized(ko, "계정 및 제공업체", "Accounts and providers").into(),
                );
            }
            if let Some(card) = d.card.as_ref().filter(|c| c.presented()) {
                for (index, link) in card.content.links.iter().enumerate() {
                    target(Area::Card(index), link.intent.clone(), link.label.clone());
                }
            }
        }
        drop(state);
        if !old.is_empty() || next.iter().any(|h| h.button.window().is_none()) {
            let children = next
                .iter()
                .map(|h| -> &NSView { &h.button })
                .collect::<Vec<_>>();
            self.surface.setSubviews(&NSArray::from_slice(&children));
        }
        self.targets.replace(next);
    }
    pub(super) fn position_targets(&self) {
        let scene = self.surface.ivars().borrow();
        if let Some(d) = scene.as_ref() {
            for item in self.targets.borrow().iter() {
                item.position(d, self.assisted.get());
            }
        }
    }
}
