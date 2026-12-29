//! A single provider's badge, status, navigation and refresh controls.
use super::*;
use objc2_app_kit::NSImage;
impl Page {
    pub(super) fn provider_header(&mut self, model: &DesktopState) -> bool {
        let Some(id) = model
            .selected_provider
            .as_ref()
            .filter(|_| model.section == Section::Providers && !model.reviewing)
        else {
            return false;
        };
        let [back, desc, ..] = model.rows.as_slice() else {
            return false;
        };
        if !matches!(
            back.action,
            Some(DesktopAction::OpenSection(
                Section::Providers | Section::Notch
            ))
        ) || desc.action.is_some()
        {
            return false;
        }
        let mtm = self.mtm;
        let x = Self::PAD;
        let nav = Button::new(
            mtm,
            &back.title,
            NSRect::ZERO,
            Click::Send(back.action.clone().expect("validated back action")),
            false,
        );
        nav.setBordered(false);
        nav.icon("chevron.backward", &back.title);
        nav.setImagePosition(NSCellImagePosition::ImageLeading);
        nav.setContentTintColor(Some(&NSColor::controlAccentColor()));
        nav.setTitle(&NSString::from_str(&format!("  {}", back.title)));
        nav.sizeToFit();
        let width = (nav.frame().size.width + 4.).min(self.width * 0.58);
        nav.setFrame(rect(x - 2., self.y, width, 26.));
        self.view.addSubview(&nav);
        let all = self.wrapped(
            &back.detail,
            11.,
            0.,
            &NSColor::secondaryLabelColor(),
            rect(
                x + width + 8.,
                self.y + 5.,
                self.width - width - 8.,
                17. * self.scale,
            ),
        );
        all.setAlignment(NSTextAlignment::Right);
        self.y += all.frame().size.height.max(21.) + 12.;
        let top = self.y;
        let background = self.panel();
        let ring = model.rings.iter().find(|s| &s.id == id);
        let subtitle = ring
            .map(|s| s.state.as_str())
            .unwrap_or_else(|| localized(self.ko, "연결 설정", "Set up"));
        let action=model.rows.iter().find(|row|matches!(&row.action,Some(DesktopAction::Command(key)) if matches!(key.as_str(),"retry"|"halt")));
        let title = self.wrapped(
            &format!("{}  ·  {subtitle}", desc.title),
            14.,
            0.26,
            &NSColor::labelColor(),
            rect(x + 46., top + 10., self.width - 88., 20. * self.scale),
        );
        let guide = self.wrapped(
            &desc.detail,
            11.,
            0.,
            &NSColor::secondaryLabelColor(),
            rect(
                x + 46.,
                top + 13. + title.frame().size.height,
                self.width - 88.,
                16. * self.scale,
            ),
        );
        self.y = guide.frame().origin.y + guide.frame().size.height + 11.;
        let mid = (self.y + top) / 2.;
        let frame = rect(x + 2., mid - 16., 32., 32.);
        let badge = NSView::initWithFrame(NSView::alloc(mtm), frame);
        let tint = match id.as_str() {
            "codex" => NSColor::systemGreenColor(),
            "claude" => NSColor::systemOrangeColor(),
            _ => NSColor::systemIndigoColor(),
        };
        color(&badge, &tint, 8.);
        let image = super::super::brand::logo(mtm, id, 19).or_else(|| {
            NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("square.grid.2x2"),
                None,
            )
        });
        if let Some(image) = image {
            let icon = NSImageView::imageViewWithImage(&image, mtm);
            icon.setContentTintColor(Some(&NSColor::whiteColor()));
            icon.setFrame(rect(6., 6., 20., 20.));
            icon.setAccessibilityElement(false);
            badge.addSubview(&icon);
        }
        self.view.addSubview(&badge);
        if let Some(row) = action
            && let Some(command) = row.action.clone()
        {
            let busy = matches!(&command,DesktopAction::Command(name) if name=="halt");
            let button = Button::new(
                mtm,
                "",
                rect(x + self.width - 34., mid - 16., 32., 32.),
                Click::Send(command),
                false,
            );
            button.setBordered(false);
            button.icon(
                if busy {
                    "xmark.circle"
                } else {
                    "arrow.clockwise"
                },
                &row.title,
            );
            self.view.addSubview(&button);
        }
        self.end_panel((background, top));
        true
    }
    pub(super) fn panel(&self) -> Retained<NSView> {
        let view = NSView::new(self.mtm);
        color(
            &view,
            &NSColor::labelColor().colorWithAlphaComponent(0.041),
            10.,
        );
        if let Some(layer) = view.layer() {
            layer.setBorderWidth(0.65);
            layer.setBorderColor(Some(&NSColor::separatorColor().CGColor()));
        }
        view.setAccessibilityElement(false);
        self.view.addSubview(&view);
        view
    }
    pub(super) fn end_panel(&self, (view, top): (Retained<NSView>, f64)) {
        view.setFrame(rect(
            Self::PAD - 10.,
            top,
            self.width + 20.,
            (self.y - top).max(0.),
        ));
    }

    pub(super) fn about(&mut self, row: &Row) {
        let mtm = self.mtm;
        let image = if super::super::services::bundled() {
            NSApplication::sharedApplication(mtm).applicationIconImage()
        } else {
            None
        }
        .unwrap_or_else(super::super::menu::mark);
        let icon = NSImageView::imageViewWithImage(&image, mtm);
        if image.isTemplate() {
            icon.setContentTintColor(Some(&NSColor::controlAccentColor()));
        }
        icon.setFrame(rect(
            Self::PAD + (self.width - 68.) / 2.,
            self.y + 7.,
            68.,
            68.,
        ));
        icon.setAccessibilityElement(false);
        self.view.addSubview(&icon);
        self.y += 85.;
        for (text, points, weight, color) in [
            (&row.title, 19., 0.3, NSColor::labelColor()),
            (&row.detail, 12., 0., NSColor::secondaryLabelColor()),
        ] {
            let line = self.wrapped(
                text,
                points,
                weight,
                &color,
                rect(Self::PAD, self.y, self.width, (points + 4.) * self.scale),
            );
            line.setAlignment(NSTextAlignment::Center);
            self.y += line.frame().size.height + 4.;
        }
        self.y += 9.;
    }
}
