//! Keep related controls together in General. On narrow pages they move below
//! the labels without changing their visual or keyboard order.
use super::*;
use coderim_presentation::widget::{Page as UsagePage, Route};
use objc2_app_kit::NSControl;

impl Page {
    pub(super) fn general_button(
        &self,
        row: &Row,
        action: DesktopAction,
        title: &str,
    ) -> Retained<Button> {
        let b = Button::new(self.mtm, title, NSRect::ZERO, Click::Send(action), false);
        self.size_button(&b);
        b.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "{} · {title}",
            row.title
        ))));
        b.sizeToFit();
        b
    }

    pub(super) fn local_service(&mut self, row: &Row, provider: &str) {
        let open = self.general_button(
            row,
            DesktopAction::OpenWidget(Route {
                page: UsagePage::Overview,
                provider: provider.into(),
            }),
            localized(self.ko, "사용량 보기", "View usage"),
        );
        let manage = self.general_button(
            row,
            DesktopAction::OpenAccounts(provider.into()),
            localized(self.ko, "계정 관리", "Accounts"),
        );
        self.view.addSubview(&open);
        self.paired_controls(row, Some(provider), &open, &manage);
    }

    // The first control is already bound to this document. The secondary
    // button always follows it in both the tab order and the subview list.
    pub(super) fn paired_controls(
        &mut self,
        row: &Row,
        provider: Option<&str>,
        first: &NSControl,
        second: &Button,
    ) {
        let secondary_width = (second.frame().size.width + 10.).max(72.);
        let primary_width = (first.frame().size.width + 10.).max(80.);
        let target = primary_width + 8. + secondary_width;
        let top = self.y;
        let leading = provider.map_or(0., |id| self.brand(id, top + 12., 22));
        let x = Self::PAD + leading;
        let stacked = self.width - target - leading < 172. * self.scale;
        let text_width = self.width - leading - if stacked { 0. } else { target + 12. };
        self.y += 10.;
        for (text, size, weight, color) in [
            (&row.title, 13., 0.23, NSColor::labelColor()),
            (&row.detail, 12., 0., NSColor::secondaryLabelColor()),
        ] {
            if !text.is_empty() {
                let label = self.wrapped(
                    text,
                    size,
                    weight,
                    &color,
                    rect(x, self.y, text_width, size * self.scale + 5.),
                );
                self.y += label.frame().size.height + 2.;
            }
        }
        let height = (29. * self.scale)
            .max(first.frame().size.height)
            .max(second.frame().size.height);
        if target > self.width {
            let y = self.y + 4.;
            first.setFrame(rect(Self::PAD, y, self.width, height));
            second.setFrame(rect(Self::PAD, y + height + 5., self.width, height));
            self.y = y + 2. * height + 14.;
        } else {
            let (left, y) = if stacked {
                let y = self.y + 4.;
                self.y = y + height + 9.;
                (x.min(Self::PAD + self.width - target), y)
            } else {
                self.y = (self.y + 8.).max(top + height + 16.);
                (
                    Self::PAD + self.width - target,
                    top + (self.y - top - height) / 2.,
                )
            };
            first.setFrame(rect(left, y, primary_width, height));
            second.setFrame(rect(left + primary_width + 8., y, secondary_width, height));
        }
        self.view.addSubview(second);
        self.separator();
    }
}
