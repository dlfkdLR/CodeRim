use super::*;
use crate::native::brand;
use objc2_app_kit::NSControl;

pub(super) const REFRESH_TAG: isize = -999;

impl Canvas<'_> {
    fn popup(&self, choices: &[Choice], provider: bool) -> Retained<NSPopUpButton> {
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(self.p.mtm),
            NSRect::ZERO,
            false,
        );
        if provider {
            popup.setControlSize(NSControlSize::Large);
        }
        popup.setFont(Some(&NSFont::systemFontOfSize_weight(
            (self.p.scale * 13.).min(17.),
            if provider { 0.25 } else { 0. },
        )));
        for (i, option) in choices.iter().enumerate() {
            popup.addItemWithTitle(&NSString::from_str(&option.title));
            if let Some(item) = popup.itemAtIndex(i as isize)
                && let Some(logo) = option
                    .logo
                    .as_ref()
                    .and_then(|key| brand::logo(self.p.mtm, key, 20))
            {
                item.setImage(Some(&logo));
            }
        }
        if provider && let Some(menu) = popup.menu() {
            menu.setMinimumWidth(272.);
        }
        let index = choices.iter().position(|o| o.selected).unwrap_or_default();
        popup.selectItemAtIndex(index as isize);
        if let Some(selected) = choices.get(index) {
            popup.setToolTip(Some(&NSString::from_str(&selected.title)));
        }
        popup.sizeToFit();
        popup
    }
    fn bind(&self, control: &NSControl, title: &str, choices: &[Choice]) {
        if let Some(first) = choices.first() {
            self.p.view.bind_choices(
                control,
                first.action.clone(),
                title,
                choices.iter().map(|item| item.action.clone()).collect(),
            );
        }
    }

    pub(super) fn header(&mut self, page: &UsagePage) {
        let mut x = self.x;
        if page.detail.is_some() {
            let action = DesktopAction::Command("usage/back".into());
            let back = Button::new(
                self.p.mtm,
                "",
                rect(x, self.p.y, 34., 34.),
                Click::Send(action),
                false,
            );
            back.icon("chevron.backward", localized(self.p.ko, "뒤로", "Back"));
            back.setBordered(false);
            self.p.view.addSubview(&back);
            x += 38.;
        }
        if page.providers.is_empty() {
            return;
        }
        let (y, width) = (self.p.y, self.width - (x - self.x));
        let provider = self.popup(&page.providers, true);
        let preferred = if !self.p.ko
            && self.p.scale <= 1.
            && page
                .providers
                .iter()
                .all(|c| matches!(c.title.as_str(), "Codex" | "Claude Code"))
        {
            142.
        } else {
            provider.frame().size.width.max(142.)
        };
        let popup_w = preferred.min((width - 88.).max(95.));
        let height = provider.frame().size.height.max(34.);
        provider.setFrame(rect(x, y, popup_w, height));
        self.bind(
            &provider,
            localized(self.p.ko, "사용량 제공업체", "Usage provider"),
            &page.providers,
        );
        let mut right = x + width;
        if let Some(id) = page
            .providers
            .iter()
            .find(|choice| choice.selected)
            .and_then(|c| c.logo.as_deref())
        {
            right -= 34.;
            let button = Button::new(
                self.p.mtm,
                "",
                rect(right, y + (height - 34.) / 2., 34., 34.),
                Click::Send(DesktopAction::Command(format!("usage-refresh/{id}"))),
                false,
            );
            let caption = if page.refreshing {
                localized(self.p.ko, "새로고침 중", "Refreshing")
            } else {
                localized(
                    self.p.ko,
                    "선택한 제공업체 새로고침",
                    "Refresh selected provider",
                )
            };
            button.icon("arrow.clockwise", caption);
            button.setTag(REFRESH_TAG);
            button.setBordered(false);
            button.setEnabled(page.can_refresh && !page.refreshing);
            self.p.view.addSubview(&button);
        }
        if let Some(choice) = &page.account {
            let space = (right - x - popup_w - 8.).max(30.);
            let title = localized(self.p.ko, "전환", "Switch");
            let caption = format!("{} · {title}", choice.title);
            let button = Button::new(
                self.p.mtm,
                title,
                NSRect::ZERO,
                Click::Send(choice.action.clone()),
                false,
            );
            button.setBordered(false);
            let font = NSFont::systemFontOfSize((13. * self.p.scale).min(17.));
            button.setFont(Some(&font));
            button.icon("arrow.left.arrow.right", &caption);
            button.setToolTip(Some(&NSString::from_str(&caption)));
            button.setAccessibilityHelp(Some(&NSString::from_str(&choice.title)));
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            button.sizeToFit();
            let w = if button.frame().size.width + 8. <= space {
                button.frame().size.width + 8.
            } else {
                button.setImagePosition(NSCellImagePosition::ImageOnly);
                30.
            };
            let account = label(
                self.p.mtm,
                &choice.title,
                &font,
                &NSColor::secondaryLabelColor(),
            );
            account.sizeToFit();
            let size = account.frame().size;
            if size.width + w + 10. <= space {
                account.setFrame(rect(
                    x + popup_w + 8.,
                    y + (height - size.height) * 0.5,
                    size.width,
                    size.height,
                ));
                self.p.view.addSubview(&account);
            }
            button.setFrame(rect(right - w, y, w, height));
            self.p.view.addSubview(&button);
        }
        self.p.y += height + 10.;
        if page.detail.is_some() {
            self.line();
            self.p.y += 10.;
            return;
        }
        let start = self.p.y;
        let n = page.tabs.len().max(1);
        let step = width / n as f64;
        let mut tab_widths = vec![];
        let mut labels = vec![];
        let mut h = 36_f64;
        let mut total = 0.;
        for tab in &page.tabs {
            let font = NSFont::systemFontOfSize_weight(self.p.scale * 13., 0.3);
            let field = label(self.p.mtm, &tab.title, &font, &NSColor::labelColor());
            field.sizeToFit();
            let w = field.frame().size.width.ceil() + 24.;
            tab_widths.push(w);
            total += w;
        }
        let mut left = x;
        for (tab, w) in page.tabs.iter().zip(tab_widths) {
            let w = if total > width { step } else { w };
            let tint = if tab.selected {
                NSColor::labelColor()
            } else {
                NSColor::secondaryLabelColor()
            };
            let field = self.p.wrapped(
                &tab.title,
                13.,
                if tab.selected { 0.30 } else { 0. },
                &tint,
                rect(left + 4., start, w - 8., 17. * self.p.scale),
            );
            field.setAlignment(NSTextAlignment::Center);
            field.setAccessibilityElement(false);
            h = h.max(field.frame().size.height + 16.);
            labels.push((tab, left, w, field));
            left += w;
        }
        self.p.y = start + h;
        self.line();
        for (tab, left, w, field) in labels {
            field.setFrameOrigin(NSPoint::new(
                left + 4.,
                start + (h - field.frame().size.height) * 0.5,
            ));
            if tab.selected {
                self.fill(
                    rect(left + 4., start + h - 1., w - 8., 2.),
                    &NSColor::controlAccentColor(),
                    1.,
                );
            }
            self.overlay(
                &tab.action,
                &tab.title,
                rect(left, start, w, h),
                tab.selected,
            );
        }
        self.p.y += 20.;
    }

    fn picker(&self, options: &Picker) -> Retained<NSControl> {
        if !options.popup && self.p.scale < 1.35 {
            let segmented = NSSegmentedControl::new(self.p.mtm);
            segmented.setSegmentCount(options.choices.len() as isize);
            segmented.setFont(Some(&NSFont::systemFontOfSize(12. * self.p.scale)));
            for (i, item) in options.choices.iter().enumerate() {
                segmented.setLabel_forSegment(&NSString::from_str(&item.title), i as isize);
                if item.selected {
                    segmented.setSelectedSegment(i as isize);
                }
            }
            segmented.sizeToFit();
            if segmented.frame().size.width + 10. <= self.width {
                return segmented.into_super();
            }
        }
        self.popup(&options.choices, false)
            .into_super()
            .into_super()
    }

    /// Return room for the heading alongside the controls. On narrow pages
    /// keep the heading and each wrapped set of pickers on separate lines.
    pub(super) fn controls(&mut self, options: &[Picker]) -> Option<f64> {
        if options.is_empty() {
            return Some(self.width);
        }
        let mut editors = vec![];
        let mut total = 0.;
        for picker in options {
            let control = self.picker(picker);
            let size = control.frame().size;
            let w = (size.width + 6.).min(self.width).max(65.);
            let h = size.height.max(24.);
            total += w + 6.;
            editors.push((picker, control, w, h));
        }
        let room = self.width - total;
        let inline = room > 165. * self.p.scale;
        let mut offset = if inline { room + 6. } else { 0. };
        let mut bottom = self.p.y;
        for (picker, control, w, h) in editors {
            if offset + w > self.width + 1. {
                offset = 0.;
                self.p.y = bottom + 5.;
            }
            control.setFrame(rect(self.x + offset, self.p.y, w, h));
            self.bind(&control, &picker.title, &picker.choices);
            bottom = bottom.max(self.p.y + h);
            offset += w + 6.;
        }
        self.p.y = bottom + if inline { 0. } else { 12. };
        inline.then_some(room - 8.)
    }

    pub(super) fn toggle(&mut self, choice: &Choice) {
        let toggle = NSSwitch::new(self.p.mtm);
        toggle.setState(isize::from(choice.selected));
        toggle.sizeToFit();
        let size = toggle.frame().size;
        let start = self.p.y;
        let field = self.p.wrapped(
            &choice.title,
            13.,
            0.,
            &NSColor::labelColor(),
            rect(
                self.x,
                start,
                self.width - size.width - 12.,
                18. * self.p.scale,
            ),
        );
        field.setAccessibilityElement(false);
        let h = field.frame().size.height.max(size.height);
        field.setFrameOrigin(NSPoint::new(
            self.x,
            start + (h - field.frame().size.height) * 0.5,
        ));
        toggle.setFrameOrigin(NSPoint::new(
            self.x + self.width - size.width,
            start + (h - size.height) * 0.5,
        ));
        self.p
            .view
            .bind_choices(&toggle, choice.action.clone(), &choice.title, vec![]);
        self.p.y += h;
    }

    pub(super) fn links(&mut self, items: &[Choice]) {
        if items.is_empty() {
            return;
        }
        let columns = if self.width / (items.len() as f64) < 145. * self.p.scale {
            1
        } else {
            items.len()
        };
        let step = (self.width + 10.) / columns as f64;
        for (i, row) in items.chunks(columns).enumerate() {
            if i > 0 {
                self.p.y += 8.;
            }
            let mut cells = vec![];
            let mut h = 38_f64;
            for (i, item) in row.iter().enumerate() {
                let left = self.x + i as f64 * step;
                let box_view = self.backdrop(8., 0.045);
                let pad = if item.symbol.is_some() { 34. } else { 12. };
                let label = self.p.wrapped(
                    &item.title,
                    13.,
                    0.2,
                    &NSColor::labelColor(),
                    rect(
                        left + pad,
                        self.p.y,
                        step - 10. - pad - 25.,
                        18. * self.p.scale,
                    ),
                );
                label.setAccessibilityElement(false);
                h = h.max(label.frame().size.height + 16.);
                cells.push((item, left, box_view, label));
            }
            for (item, left, box_view, label) in cells {
                let frame = rect(left, self.p.y, step - 10., h);
                box_view.setFrame(frame);
                label.setFrameOrigin(NSPoint::new(
                    label.frame().origin.x,
                    self.p.y + (h - label.frame().size.height) * 0.5,
                ));
                let y = self.p.y + h / 2. - 8.;
                if let Some(icon) = &item.symbol {
                    self.symbol(
                        icon,
                        rect(left + 10., y, 16., 16.),
                        &NSColor::controlAccentColor(),
                    );
                }
                self.symbol(
                    "chevron.right",
                    rect(left + step - 32., y, 14., 16.),
                    &NSColor::tertiaryLabelColor(),
                );
                self.overlay(&item.action, &item.title, frame, item.selected);
            }
            self.p.y += h;
        }
    }
}
