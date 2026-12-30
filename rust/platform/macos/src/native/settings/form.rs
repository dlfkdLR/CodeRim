//! Each settings page owns its bindings. A delayed menu action cannot index
//! into a later page's rows or switch the wrong preference.
use super::*;
use objc2::Message;
use objc2_app_kit::{NSControl, NSPopUpButton, NSSegmentedControl, NSSwitch};
use std::cell::RefCell;

#[derive(Default)]
pub(super) struct Bindings(RefCell<Vec<Binding>>);

struct Binding {
    action: DesktopAction,
    choices: Vec<DesktopAction>,
}

impl Settings {
    pub(in crate::native) fn usage_choice(
        &self,
        expected: &DesktopAction,
        apply: bool,
    ) -> Option<Retained<NSControl>> {
        self.scroll
            .documentView()?
            .downcast::<Document>()
            .ok()?
            .select_choice(expected, apply)
    }
}

impl Document {
    fn bind(&self, control: &NSControl, action: DesktopAction, title: &str) {
        self.bind_choices(control, action, title, vec![]);
    }

    pub(super) fn bind_choices(
        &self,
        control: &NSControl,
        action: DesktopAction,
        title: &str,
        choices: Vec<DesktopAction>,
    ) {
        let mut bindings = self.ivars().0.borrow_mut();
        bindings.push(Binding { action, choices });
        control.setTag(bindings.len() as isize);
        control.setAccessibilityLabel(Some(&NSString::from_str(title)));
        // SAFETY: AppKit weakly references the owning page, whose selector
        // is declared with a single NSControl argument.
        unsafe {
            control.setTarget(Some(self));
            control.setAction(Some(sel!(codeRimSetting:)));
        }
        self.addSubview(control);
    }

    pub(super) fn action(&self, control: &NSControl) -> Option<DesktopAction> {
        if control.action() != Some(sel!(codeRimSetting:)) || !control.isDescendantOf(self) {
            return None;
        }
        let index = usize::try_from(control.tag()).ok()?.checked_sub(1)?;
        self.ivars()
            .0
            .borrow()
            .get(index)
            .map(|entry| entry.action.clone())
    }

    fn choices(&self, control: &NSControl) -> Option<Vec<DesktopAction>> {
        let index = usize::try_from(control.tag()).ok()?.checked_sub(1)?;
        self.ivars()
            .0
            .borrow()
            .get(index)
            .map(|entry| entry.choices.clone())
    }

    /// The isolated AppKit flow drives the real editor and its action target.
    fn select_choice(&self, expected: &DesktopAction, apply: bool) -> Option<Retained<NSControl>> {
        for control in self
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<NSControl>().ok())
        {
            let Some(choices) = self.choices(&control) else {
                continue;
            };
            let Some(index) = choices.iter().position(|action| action == expected) else {
                continue;
            };
            if !apply {
                return Some(control);
            }
            if let Some(popup) = control.downcast_ref::<NSPopUpButton>() {
                popup.selectItemAtIndex(index as isize);
            } else if let Some(segments) = control.downcast_ref::<NSSegmentedControl>() {
                segments.setSelectedSegment(index as isize);
            } else {
                continue;
            }
            return Some(control);
        }
        None
    }

    pub(super) fn change_setting(&self, sender: &NSControl) {
        // Layout can ask for a binding on a detached page. Delivery needs
        // a current control, including menu and segmented-control callbacks.
        if sender.window().is_none() || !sender.isEnabled() || sender.isHiddenOrHasHiddenAncestor()
        {
            return;
        }
        let _page = self.retain();
        let Some(mut action) = self.action(sender) else {
            return;
        };
        if let DesktopAction::Command(ref key) = action {
            if let Some(tag) = key.strip_prefix("copy-usage-id/") {
                self.copy_usage_id(tag);
                return;
            }
            let index = sender
                .downcast_ref::<NSPopUpButton>()
                .map(|p| p.indexOfSelectedItem())
                .or_else(|| {
                    sender
                        .downcast_ref::<NSSegmentedControl>()
                        .map(|s| s.selectedSegment())
                });
            if let Some(i) = index {
                if i < 0 {
                    return;
                }
                let Some(choices) = self.choices(sender) else {
                    return;
                };
                if choices.is_empty() {
                    action = DesktopAction::Command(format!("choose/{key}/{i}"));
                } else {
                    let Some(choice) = choices.get(i as usize) else {
                        return;
                    };
                    action = choice.clone();
                }
            }
        }
        super::super::active(|shell| shell.dispatch(action));
    }
}

impl Page {
    pub(super) fn group_title(&mut self, heading: &str) {
        self.y += if self.y <= 10. { 8. } else { 19. };
        let title = self.wrapped(
            heading,
            12.,
            0.28,
            &NSColor::secondaryLabelColor(),
            rect(Self::PAD, self.y, self.width, 17. * self.scale),
        );
        self.y += title.frame().size.height + 6.;
    }

    fn editor(&self, model: &DesktopState, index: usize) -> Option<Retained<NSControl>> {
        if let Some(toggle) = model.form.switches.get(&index) {
            let editor = NSSwitch::new(self.mtm);
            editor.setState(isize::from(*toggle));
            editor.sizeToFit();
            return Some(editor.into_super());
        }
        let options = model.form.menus.get(&index)?;
        if options.segmented && self.scale < 1.3 {
            let editor = NSSegmentedControl::new(self.mtm);
            editor.setSegmentCount(options.labels.len() as isize);
            for (i, title) in options.labels.iter().enumerate() {
                editor.setLabel_forSegment(&NSString::from_str(title), i as isize);
            }
            editor.setSelectedSegment(options.selection as isize);
            editor.sizeToFit();
            if editor.frame().size.width <= self.width * 0.60 {
                return Some(editor.into_super());
            }
        }
        let editor = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.mtm),
            NSRect::ZERO,
            false,
        );
        editor.setFont(Some(&NSFont::systemFontOfSize((self.scale * 13.).min(17.))));
        for text in &options.labels {
            editor.addItemWithTitle(&NSString::from_str(text));
        }
        editor.selectItemAtIndex(options.selection as isize);
        if let Some(selected) = options.labels.get(options.selection) {
            editor.setToolTip(Some(&NSString::from_str(selected)));
        }
        editor.sizeToFit();
        Some(editor.into_super().into_super())
    }

    pub(super) fn setting(&mut self, model: &DesktopState, index: usize, row: &Row) -> bool {
        let Some(action) = row.action.as_ref() else {
            return false;
        };
        if model.section == Section::General
            && let DesktopAction::OpenAccounts(provider) = action
            && matches!(provider.as_str(), "codex" | "claude")
        {
            self.local_service(row, provider);
            return true;
        }
        let Some(editor) = self.editor(model, index) else {
            return false;
        };
        if action == &DesktopAction::CheckUpdates && model.section == Section::General {
            self.view.bind(
                &editor,
                DesktopAction::Command("update-mode".into()),
                &row.title,
            );
            let check = self.general_button(
                row,
                DesktopAction::CheckUpdates,
                localized(self.ko, "지금 확인", "Check now"),
            );
            self.paired_controls(row, None, &editor, &check);
            return true;
        }
        let is_switch = model.form.switches.contains_key(&index);
        let target = editor.frame().size;
        let width = if is_switch {
            target.width.max(34.)
        } else {
            (target.width + 6.).max(110.).min(self.width * 0.62)
        };
        let height = target.height.max(22.);
        let top = self.y;
        let stacked = !is_switch && self.width - width < 142. * self.scale;
        let leading = match action {
            DesktopAction::Command(key) if model.section == Section::Notch && is_switch => key
                .strip_prefix("notch-provider/")
                .map_or(0., |id| self.brand(id, top + 8., 22)),
            _ => 0.,
        };
        let available = if stacked {
            self.width
        } else {
            self.width - width - leading - 14.
        };
        let label = self.wrapped(
            &row.title,
            13.,
            0.,
            &NSColor::labelColor(),
            rect(Self::PAD + leading, top + 9., available, 18. * self.scale),
        );
        let label_h = label.frame().size.height;
        label.setAccessibilityElement(false);
        self.y += if stacked {
            label_h + height + 23.
        } else {
            label_h.max(height) + 16.
        };
        let mid = top + (self.y - top) / 2.;
        if !stacked {
            label.setFrameOrigin(NSPoint::new(Self::PAD + leading, mid - label_h / 2.));
        }
        let (x, y) = if stacked {
            (Self::PAD, self.y - height - 8.)
        } else {
            (Self::PAD + self.width - width, mid - height / 2.)
        };
        editor.setFrame(rect(x, y, width, height));
        self.view.bind(&editor, action.clone(), &row.title);
        self.separator();
        true
    }
}
