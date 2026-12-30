use super::*;

impl Notch {
    pub(super) fn close_popup(&self) {
        if let Some(menu) = self.popup.take() {
            menu.cancelTrackingWithoutAnimation();
            menu.removeAllItems();
        }
        self.commands.borrow_mut().clear();
    }
    pub(super) fn menu_press(&self, item: &NSMenuItem, shell: &Shell) {
        let Some(index) = usize::try_from(item.tag())
            .ok()
            .and_then(|v| v.checked_sub(1))
        else {
            return;
        };
        let intent = self
            .commands
            .borrow()
            .get(index)
            .filter(|(current, _)| std::ptr::eq(&**current, item) && item.isEnabled())
            .map(|(_, intent)| intent.clone());
        if let Some(intent) = intent {
            self.activate(&intent, shell);
        }
    }
    pub(in crate::native) fn make_menu(
        &self,
        model: &DesktopState,
        context: bool,
    ) -> Retained<NSMenu> {
        self.make_menu_at(model, context, None)
    }

    pub(in crate::native) fn make_menu_at(
        &self,
        model: &DesktopState,
        context: bool,
        clicked: Option<usize>,
    ) -> Retained<NSMenu> {
        let ko = model.ko;
        let mtm = self.surface.mtm();
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), ns_string!("CodeRim"));
        menu.setAutoenablesItems(false);
        let mut actions = self.commands.borrow_mut();
        actions.clear();
        let mut add =
            |parent: &NSMenu, title: &str, intent: Intent, enabled: bool, checked: bool| {
                // SAFETY: This surface remains alive through menu tracking and
                // codeRimNotchMenu: takes its original NSMenuItem sender.
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(title),
                        Some(sel!(codeRimNotchMenu:)),
                        ns_string!(""),
                    )
                };
                unsafe {
                    item.setTarget(Some(&self.surface));
                }
                actions.push((item.clone(), intent));
                item.setTag(actions.len() as isize);
                item.setEnabled(enabled);
                item.setState(isize::from(checked));
                parent.addItem(&item);
                item
            };
        if context {
            add(
                &menu,
                localized(ko, "열어 두기", "Keep open"),
                Intent::Pin,
                model.hover,
                self.pinned.get() || !model.hover,
            );
            if let Some(p) = self.layout()
                && p.capacity < model.notch_count()
            {
                let total = model.notch_count();
                add(
                    &menu,
                    &range(p, total, ko),
                    Intent::Read("range".into()),
                    false,
                    false,
                );
                for forward in [false, true] {
                    add(
                        &menu,
                        page_title(forward, ko),
                        Intent::Page(forward),
                        p.page(forward, total).is_some(),
                        false,
                    );
                }
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        add(
            &menu,
            localized(ko, "전체 새로고침", "Refresh all"),
            Intent::Send(DesktopAction::Refresh),
            can_refresh(model),
            false,
        );
        add(
            &menu,
            localized(ko, "노치 설정…", "Notch settings…"),
            Intent::Settings,
            true,
            false,
        );
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        if context && !model.rings.is_empty() {
            if let Some(ring) = clicked.and_then(|index| model.notch_rings().nth(index)) {
                let title = if ko {
                    format!("노치에서 {} 숨기기", ring.label)
                } else {
                    format!("Hide {} from notch", ring.label)
                };
                add(
                    &menu,
                    &title,
                    Intent::Send(DesktopAction::Command(format!("notch-hide/{}", ring.id))),
                    true,
                    false,
                );
            }
            let title = NSString::from_str(localized(
                ko,
                "노치에 표시할 서비스",
                "Services in the notch",
            ));
            let list = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
            list.setAutoenablesItems(false);
            for ring in &model.rings {
                let action = DesktopAction::Command(format!("notch-provider/{}", ring.id));
                let item = add(
                    &list,
                    &ring.label,
                    Intent::Send(action),
                    true,
                    model.shows_in_notch(&ring.id),
                );
                if let Some(logo) = super::super::brand::logo(mtm, &ring.id, 18) {
                    item.setImage(Some(&logo));
                }
            }
            list.addItem(&NSMenuItem::separatorItem(mtm));
            add(
                &list,
                localized(ko, "모두 표시", "Show all"),
                Intent::Send(DesktopAction::Command("notch-all".into())),
                true,
                model.notch_providers.is_none(),
            );
            let parent = NSMenuItem::new(mtm);
            parent.setTitle(&title);
            parent.setSubmenu(Some(&list));
            menu.addItem(&parent);
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        for ring in model.notch_rings() {
            let Some(action) = &ring.card.account else {
                continue;
            };
            if ring.id == "ollama-local" {
                continue;
            }
            let title = match ring.card.plan.as_deref() {
                Some(plan) => format!("{}   ·   {plan}", ring.label),
                None => ring.label.clone(),
            };
            let item = add(&menu, &title, Intent::Send(action.clone()), true, false);
            if let Some(logo) = super::super::brand::logo(mtm, &ring.id, 18) {
                item.setImage(Some(&logo));
            }
        }
        add(
            &menu,
            localized(ko, "제공업체 관리…", "Manage providers…"),
            Intent::Send(DesktopAction::OpenSection(Section::Providers)),
            true,
            false,
        );
        menu
    }
    pub(in crate::native) fn menu(&self, event: Option<&NSEvent>, shell: &Shell) {
        if !shell.can_navigate()
            || !self.available(&shell.model.borrow())
            || self.popup.borrow().is_some()
        {
            return;
        }
        let Some(p) = self.layout() else {
            return;
        };
        // Resolve the event before dismissing the current card. Carry the
        // stable provider ID in the command even if the visible page changes.
        let clicked = event.and_then(|event| {
            let scene = self.surface.ivars().borrow();
            match scene.as_ref()?.hit(event.locationInWindow()).area? {
                Area::Ring(i) => Some(p.first + i),
                _ => None,
            }
        });
        self.assist(false);
        self.forget_card();
        self.sync_targets(&shell.model.borrow());
        self.surface.setNeedsDisplay(true);
        let menu = {
            let model = shell.model.borrow();
            if event.is_none() && (!model.notch_rings().any(|r| r.card.account.is_some())) {
                drop(model);
                shell.open(Section::Providers);
                return;
            }
            if clicked.is_some() {
                self.make_menu_at(&model, true, clicked)
            } else {
                self.make_menu(&model, event.is_some())
            }
        };
        self.clear_deadline.set(None);
        self.fold_deadline.set(None);
        self.popup.replace(Some(menu.clone()));
        shell.reposition();
        if let Some(event) = event {
            NSMenu::popUpContextMenu_withEvent_forView(&menu, event, &self.surface);
        } else {
            let center = paint::point(p.control(p.leading, true).mid());
            menu.popUpMenuPositioningItem_atLocation_inView(None, center, Some(&self.surface));
        }
        self.popup.borrow_mut().take();
        self.commands.borrow_mut().clear();
        shell.reposition();
        self.cursor(&shell.model.borrow());
    }
}

pub(super) fn page_title(forward: bool, ko: bool) -> &'static str {
    if forward {
        localized(ko, "다음 제공업체", "Next providers")
    } else {
        localized(ko, "이전 제공업체", "Previous providers")
    }
}
pub(super) fn range(p: Layout, total: usize, ko: bool) -> String {
    let (first, last) = (p.first + 1, p.first + p.count);
    if ko {
        format!("제공업체 {first}–{last} / {total}")
    } else {
        format!("Providers {first}–{last} of {total}")
    }
}
