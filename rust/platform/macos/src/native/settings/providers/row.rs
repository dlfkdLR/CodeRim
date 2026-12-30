//! Shared rows for the provider list and sheet. Only monitored rows can move.
use super::*;
use objc2::Message;
use objc2_app_kit::NSEvent;

struct Item {
    id: String,
    start: Cell<Option<NSPoint>>,
    marker: Option<NSRect>,
}
define_class!(
    // SAFETY: A drag is confined to this document. No external drag pasteboard
    // is used. Only opaque IDs of two visible provider rows can be sent.
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="CodeRimProviderDrag"]
    #[ivars=Item]
    struct Drag;
    impl Drag {
        #[unsafe(method(mouseDown:))]
        fn down(&self,event:&NSEvent){self.ivars().start.set(Some(event.locationInWindow()));}
        #[unsafe(method(mouseDragged:))]
        fn drag(&self,event:&NSEvent) {
            if self.ivars().start.get().is_none() || self.ivars().marker.is_none() {return;}
            self.autoscroll(event);
            self.mark(event,false);
        }
        #[unsafe(method(mouseUp:))]
        fn up(&self,event:&NSEvent){
            let _sender=self.retain();
            let Some(p)=self.ivars().start.take() else {return;};
            let q=event.locationInWindow();
            let selected=self.mark(event,true);
            let id=&self.ivars().id;
            if self.window().is_none() {return;}
            if (p.x-q.x).hypot(p.y-q.y)<4. {
                active(|s|s.dispatch(DesktopAction::SelectProvider(id.clone())));
            } else if let Some(to)=selected && &to!=id {
                active(|s|s.dispatch(DesktopAction::Command(format!("reorder/{id}/{to}"))));
            }
        }
    }
);

impl Drag {
    fn mark(&self, event: &NSEvent, clear: bool) -> Option<String> {
        self.ivars().marker?;
        // SAFETY: on the main thread inside a drag callback, retaining the
        // owning document for this complete, synchronous hit test.
        let parent = unsafe { self.superview() }?;
        let point = parent.convertPoint_fromView(event.locationInWindow(), None);
        let mut found = None;
        for v in parent
            .subviews()
            .iter()
            .filter_map(|v| v.downcast::<Drag>().ok())
        {
            let Some(f) = v.ivars().marker else { continue };
            let hit = (f.origin.x..=f.origin.x + f.size.width).contains(&point.x)
                && (f.origin.y..f.origin.y + f.size.height).contains(&point.y);
            if hit {
                found = Some(v.ivars().id.clone());
            }
            if let Some(layer) = v.layer() {
                layer.setBorderColor(Some(&NSColor::controlAccentColor().CGColor()));
                layer.setBorderWidth(if hit && !clear { 1.5 } else { 0. });
            }
        }
        found
    }
}

impl Page {
    pub(super) fn provider_icon(
        &self,
        row: &Entry<'_>,
        symbol: &str,
        verb: &str,
        action: DesktopAction,
    ) -> Retained<Button> {
        let edge = if self.scale > 1.1 { 34. } else { 28. };
        let button = Button::new(
            self.mtm,
            "",
            rect(0., 0., edge, edge),
            Click::Send(action),
            false,
        );
        button.icon(symbol, &format!("{} · {verb}", row.title));
        button.setBordered(false);
        button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        button
    }

    pub(super) fn provider_row(
        &mut self,
        entry: &Entry<'_>,
        detail: &Button,
        actions: &[Retained<Button>],
        order: bool,
    ) {
        let left = Self::PAD;
        let right = left + self.width;
        let start = self.y;
        let grip = if order { 22. } else { 0. };
        let text_x = left + grip + 40.;
        let detail_x = right - detail.frame().size.width;
        let extra = actions
            .iter()
            .map(|b| b.frame().size.width + 5.)
            .sum::<f64>();
        let stack = extra > 0. && detail_x - extra - text_x < 128. * self.scale;
        let tools_x = if stack { detail_x } else { detail_x - extra };
        let text_w = tools_x - text_x - 6.;
        let title = self.wrapped(
            entry.title,
            13.,
            0.25,
            &NSColor::labelColor(),
            rect(text_x, start + 10., text_w, 17. * self.scale),
        );
        let note = self.wrapped(
            entry.detail,
            12.,
            0.,
            &NSColor::secondaryLabelColor(),
            rect(
                text_x,
                start + 12. + title.frame().size.height,
                text_w,
                16. * self.scale,
            ),
        );
        self.y = note.frame().origin.y + note.frame().size.height + 10.;
        let center = (start + self.y) / 2.;
        let icon_left = left + grip;
        if order
            && let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("line.3.horizontal"),
                None,
            )
        {
            let handle = NSImageView::imageViewWithImage(&image, self.mtm);
            handle.setFrame(rect(left, center - 8., 14., 16.));
            handle.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            handle.setAccessibilityElement(false);
            self.view.addSubview(&handle);
        }
        logo(&self.view, entry.id, icon_left, center - 14.);
        let area = rect(left - 5., start + 2., tools_x - left, self.y - start - 4.);
        detail.setFrameOrigin(NSPoint::new(
            detail_x,
            center - detail.frame().size.height / 2.,
        ));
        self.view.addSubview(detail);
        let tool_h = actions
            .iter()
            .map(|b| b.frame().size.height)
            .fold(0., f64::max);
        let tool_y = if stack {
            self.y + tool_h / 2. - 3.
        } else {
            center
        };
        let mut x = if stack { right - extra } else { tools_x };
        for action in actions {
            let size = action.frame().size;
            action.setFrameOrigin(NSPoint::new(x, tool_y - size.height / 2.));
            self.view.addSubview(action);
            x += size.width + 5.;
        }
        if stack {
            self.y += tool_h + 4.;
        }
        let item = Item {
            id: entry.id.into(),
            start: Cell::new(None),
            marker: order.then(|| rect(left - 8., start, self.width + 16., self.y - start)),
        };
        let allocated = Drag::alloc(self.mtm).set_ivars(item);
        // SAFETY: NSView's designated initializer takes one frame.
        let drag: Retained<Drag> = unsafe { msg_send![super(allocated), initWithFrame:area] };
        drag.setAccessibilityElement(false);
        if order {
            drag.setWantsLayer(true);
            drag.setToolTip(Some(&NSString::from_str(localized(
                self.ko,
                "드래그하여 순서 변경",
                "Drag to reorder",
            ))));
        } else {
            drag.setToolTip(detail.accessibilityHelp().as_deref());
        }
        self.view.addSubview(&drag);
    }
}
