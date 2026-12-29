//! A card opens settings. Only an explicit Add or Retry button requests work.
use super::super::{Shell, active};
use super::*;
use coderim_contracts::Descriptor;
use coderim_presentation::provider::{Choice, Status};
use objc2::Message;
use objc2_app_kit::{NSEvent, NSImage};
use std::{cell::RefCell, collections::BTreeSet};

struct Item {
    id: String,
    start: Cell<Option<NSPoint>>,
    marker: NSRect,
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
            if self.ivars().start.get().is_none() {return;}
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
            let f = v.ivars().marker;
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

fn logo(view: &NSView, id: &str, x: f64, y: f64) {
    let mtm = view.mtm();
    let box_view = NSView::initWithFrame(NSView::alloc(mtm), rect(x, y, 28., 28.));
    color(
        &box_view,
        &NSColor::labelColor().colorWithAlphaComponent(0.075),
        7.,
    );
    let logo = super::super::brand::logo(mtm, id, 19).or_else(|| {
        NSImage::imageWithSystemSymbolName_accessibilityDescription(
            ns_string!("square.grid.2x2"),
            None,
        )
    });
    if let Some(image) = logo {
        let badge = NSImageView::imageViewWithImage(&image, mtm);
        badge.setFrame(rect(4., 4., 20., 20.));
        badge.setContentTintColor(Some(&NSColor::labelColor()));
        badge.setAccessibilityElement(false);
        box_view.addSubview(&badge);
    }
    view.addSubview(&box_view);
}

impl Page {
    pub(super) fn provider_list(&mut self, model: &DesktopState, added: &[String]) {
        let ko = self.ko;
        let searching = !model.search.trim().is_empty();
        let rows = model
            .rows
            .iter()
            .filter_map(|row| {
                let Some(DesktopAction::SelectProvider(id)) = &row.action else {
                    return None;
                };
                (searching || added.contains(id)).then_some((id, row))
            })
            .collect::<Vec<_>>();
        let visible: Vec<_> = rows
            .iter()
            .filter_map(|(id, _)| added.contains(id).then_some(*id))
            .collect();
        let mut available = false;
        if !visible.is_empty() || rows.is_empty() {
            self.group_title(localized(ko, "추가됨", "Added Providers"));
        }
        let top = self.y;
        let background = NSView::new(self.mtm);
        color(
            &background,
            &NSColor::labelColor().colorWithAlphaComponent(0.045),
            14.,
        );
        if let Some(layer) = background.layer() {
            layer.setBorderWidth(1.);
            layer.setBorderColor(Some(
                &NSColor::separatorColor()
                    .colorWithAlphaComponent(0.18)
                    .CGColor(),
            ));
        }
        self.view.addSubview(&background);
        self.y += 4.;
        if rows.is_empty() {
            self.y += 8.;
            let text = if searching {
                localized(ko, "검색 결과가 없습니다.", "No matching providers.")
            } else {
                localized(
                    ko,
                    "제공업체를 추가하면 이곳에서 한도와 사용량을 관리할 수 있습니다.",
                    "Add a provider to manage limits and usage here.",
                )
            };
            let caption = self.wrapped(
                text,
                13.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(Self::PAD + 14., self.y, self.width - 28., 20.),
            );
            self.y += caption.frame().size.height + 10.;
        }
        for (id, row) in rows {
            let linked = added.contains(id);
            if !linked && !available {
                self.group_title(localized(ko, "추가 가능", "Available to add"));
                available = true;
            }
            let start = self.y;
            let index = visible.iter().position(|v| *v == id);
            let order = linked && visible.len() > 1;
            let grip = if order { 21. } else { 0. };
            let bell = if linked { 29. } else { 0. };
            let tools = if order { 52. } else { 0. } + if linked { 30. } else { 0. };
            let button = Button::new(
                self.mtm,
                localized(ko, "상세", "Details"),
                NSRect::ZERO,
                Click::Send(DesktopAction::SelectProvider(id.clone())),
                false,
            );
            button.setControlSize(NSControlSize::Small);
            button.sizeToFit();
            let detail_width = (button.frame().size.width + 8.).max(63.);
            let available = self.width - 76. - grip - tools - bell - detail_width;
            let stacked = available < 100. * self.scale;
            let text_w = if stacked {
                self.width - 74. - grip
            } else {
                available
            };
            let title = self.wrapped(
                &row.title,
                13.,
                0.24,
                &NSColor::labelColor(),
                rect(
                    Self::PAD + 53. + grip,
                    self.y + 7.,
                    text_w,
                    16. * self.scale,
                ),
            );
            let detail = self.wrapped(
                &row.detail,
                11.,
                0.,
                &NSColor::secondaryLabelColor(),
                rect(
                    Self::PAD + 53. + grip,
                    self.y + 9. + title.frame().size.height,
                    text_w,
                    14. * self.scale,
                ),
            );
            self.y = detail.frame().origin.y + detail.frame().size.height + 8.;
            let center = (start + self.y) / 2.;
            if order
                && let Some(icon) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    ns_string!("line.3.horizontal"),
                    None,
                )
            {
                let handle = NSImageView::imageViewWithImage(&icon, self.mtm);
                handle.setFrame(rect(Self::PAD + 13., center - 8., 14., 16.));
                handle.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                handle.setAccessibilityElement(false);
                self.view.addSubview(&handle);
            }
            logo(&self.view, id, Self::PAD + 14. + grip, center - 14.);
            let end = Self::PAD + self.width - 10.;
            let y = if stacked {
                self.y += 31.;
                self.y - 34.
            } else {
                center - 13.
            };
            let x = end - tools - detail_width;
            if linked {
                let muted = model.form.muted_providers.contains(id);
                let toggle = Button::new(
                    self.mtm,
                    "",
                    rect(x - bell, y, 26., 26.),
                    Click::Send(DesktopAction::Command(format!("list-mute/{id}"))),
                    false,
                );
                let label = if !model.alerts {
                    localized(ko, "한도 알림 꺼짐", "Limit alerts are off")
                } else if muted {
                    localized(ko, "알림 음소거 해제", "Unmute limit alerts")
                } else {
                    localized(ko, "알림 음소거", "Mute limit alerts")
                };
                toggle.icon(
                    if muted { "bell.slash" } else { "bell" },
                    &format!("{} · {label}", row.title),
                );
                toggle.setBordered(false);
                toggle.setEnabled(model.alerts);
                self.view.addSubview(&toggle);
            }
            button.setFrame(rect(x, y, detail_width, 26.));
            button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                "{} · {}",
                row.title,
                localized(ko, "상세", "Details")
            ))));
            self.view.addSubview(&button);
            if order && let Some(index) = index {
                for (offset, symbol, other, caption) in [
                    (
                        0.,
                        "chevron.up",
                        index.checked_sub(1),
                        localized(ko, "위로", "Move up"),
                    ),
                    (
                        25.,
                        "chevron.down",
                        Some(index + 1),
                        localized(ko, "아래로", "Move down"),
                    ),
                ] {
                    let peer = other.and_then(|i| visible.get(i)).copied();
                    let action =
                        DesktopAction::Command(format!("reorder/{id}/{}", peer.unwrap_or(id)));
                    let move_row = Button::new(
                        self.mtm,
                        "",
                        rect(x + detail_width + offset, y, 24., 26.),
                        Click::Send(action),
                        false,
                    );
                    move_row.icon(symbol, &format!("{} · {caption}", row.title));
                    move_row.setBordered(false);
                    move_row.setEnabled(peer.is_some());
                    self.view.addSubview(&move_row);
                }
                let frame = rect(
                    Self::PAD + 7.,
                    start + 2.,
                    if stacked {
                        self.width - 14.
                    } else {
                        x - bell - Self::PAD - 14.
                    },
                    center * 2. - start * 2. - 4.,
                );
                let item = Item {
                    id: id.clone(),
                    start: Cell::new(None),
                    marker: rect(Self::PAD, start, self.width, self.y - start),
                };
                let allocated = Drag::alloc(self.mtm).set_ivars(item);
                // SAFETY: The NSView designated initializer takes one frame.
                let drag: Retained<Drag> =
                    unsafe { msg_send![super(allocated),initWithFrame:frame] };
                drag.setWantsLayer(true);
                drag.setAccessibilityElement(false);
                drag.setToolTip(Some(&NSString::from_str(localized(
                    ko,
                    "드래그하여 순서 변경",
                    "Drag to reorder",
                ))));
                self.view.addSubview(&drag);
            }
            if linked {
                let remove = Button::new(
                    self.mtm,
                    "",
                    rect(end - 28., y, 27., 26.),
                    Click::Send(DesktopAction::Disconnect(id.clone())),
                    false,
                );
                remove.icon(
                    "minus.circle",
                    &format!(
                        "{} · {}",
                        row.title,
                        localized(ko, "모니터링 중지", "Stop monitoring")
                    ),
                );
                remove.setBordered(false);
                self.view.addSubview(&remove);
            }
            self.separator();
        }

        self.y += 8.;
        let add = Button::new(
            self.mtm,
            localized(ko, "＋  제공업체 추가", "＋  Add Provider"),
            NSRect::ZERO,
            Click::Send(DesktopAction::Command("provider-picker".into())),
            false,
        );
        add.sizeToFit();
        add.setFrame(rect(
            Self::PAD + 11.,
            self.y,
            (add.frame().size.width + 12.).min(self.width - 28.),
            29.,
        ));

        self.view.addSubview(&add);
        self.y += 38.;
        background.setFrame(rect(Self::PAD, top, self.width, self.y - top));
        self.y += 9.;
        let note=self.wrapped(localized(ko,"제공업체를 제거해도 로그인과 기존 기록은 유지됩니다. 언제든지 다시 추가할 수 있습니다.",
            "Removing a provider stops monitoring. Your login and device history stay intact. You can add it back at any time."),
            11.,0.,&NSColor::secondaryLabelColor(),rect(Self::PAD+12.,self.y,self.width-24.,16.*self.scale));
        self.y += note.frame().size.height + 12.;
    }
}

pub(in super::super) struct Picker {
    pub(in super::super) panel: Retained<NSWindow>,
    pub(in super::super) search: Retained<NSSearchField>,
    pub(in super::super) scroll: Retained<NSScrollView>,
    initial: Vec<String>,
    choices: RefCell<Vec<Choice>>,
    pending: RefCell<BTreeSet<String>>,
    heading: Retained<NSTextField>,
    ko: bool,
    scale: f64,
}

/// Sheet state lives only until the detail back action or a change of context.
pub(super) struct SheetOrigin {
    query: String,
    top: f64,
    initial: Vec<String>,
    provider: String,
}

impl Picker {
    fn new(shell: &Shell, initial: Vec<String>, choices: Vec<Choice>, ko: bool) -> Self {
        let mtm = shell.app.mtm();
        let host = &shell.settings.window;
        let size = host.contentView().expect("settings content").bounds().size;
        let width = (size.width - 24.).clamp(350., 600.);
        let height = (size.height - 18.).clamp(296., 520.);
        // SAFETY: the window is retained by Picker through endSheet.
        let panel = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0., 0., width, height),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe {
            panel.setReleasedWhenClosed(false);
        }
        let title = localized(ko, "제공업체 추가", "Add Provider");
        panel.setTitle(&NSString::from_str(title));
        let root = backdrop(mtm, rect(0., 0., width, height));
        panel.setContentView(Some(&root));
        let heading = label(
            mtm,
            title,
            &NSFont::systemFontOfSize_weight(17., 0.3),
            &NSColor::labelColor(),
        );
        heading.setFrame(rect(20., height - 43., width - 116., 27.));
        root.addSubview(&heading);
        let close = Button::new(
            mtm,
            localized(ko, "완료", "Done"),
            rect(width - 92., height - 44., 75., 30.),
            Click::Send(DesktopAction::Command("close-picker".into())),
            false,
        );
        close.setKeyEquivalent(ns_string!("\u{1b}"));
        root.addSubview(&close);
        let search = NSSearchField::initWithFrame(
            NSSearchField::alloc(mtm),
            rect(19., height - 82., width - 38., 29.),
        );
        let placeholder = NSString::from_str(localized(
            ko,
            "서비스 이름, 설명 또는 ID 검색",
            "Search by name, description or ID",
        ));
        search.setPlaceholderString(Some(&placeholder));
        search.setAccessibilityLabel(Some(&placeholder));
        search.setSendsSearchStringImmediately(true);
        search.setSendsWholeSearchString(false);
        search.setMaximumRecents(0);
        search.setRecentsAutosaveName(None);
        // SAFETY: same owner and signature as the settings search field.
        unsafe {
            search.setTarget(Some(&shell.delegate));
            search.setAction(Some(sel!(codeRimPickerSearch:)));
        }
        root.addSubview(&search);
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            rect(0., 8., width, height - 100.),
        );
        scroll.setHasVerticalScroller(true);
        scroll.setHasHorizontalScroller(false);
        scroll.setDrawsBackground(false);
        scroll.setAutohidesScrollers(scroll.scrollerStyle() != NSScrollerStyle::Legacy);
        root.addSubview(&scroll);
        Self {
            panel,
            search,
            scroll,
            initial,
            choices: RefCell::new(choices),
            pending: RefCell::default(),
            heading,
            ko,
            scale: system_scale(),
        }
    }

    fn matches(&self, d: &Descriptor, needle: &str) -> bool {
        let alias = match d.id.as_str() {
            "codex" => "openai chatgpt",
            "claude" => "anthropic claude code",
            "gemini" => "google antigravity gemini",
            "gemini-cli" => "google gemini cli",
            "opencode" => "opencode go",
            "bedrock" => "aws amazon",
            "azureopenai" => "microsoft azure openai",
            _ => "",
        };
        [&d.id, d.display_name(), &d.guide, &d.guide_ko, alias]
            .iter()
            .any(|s| s.to_lowercase().contains(needle))
    }

    pub(in super::super) fn render(&self) {
        self.redraw(0., None);
    }

    fn update(&self) {
        let focus = self
            .panel
            .firstResponder()
            .and_then(|v| v.downcast::<Button>().ok())
            .and_then(|b| b.navigation_action());
        self.redraw(self.scroll.documentVisibleRect().origin.y, focus);
    }

    fn redraw(&self, top: f64, focus: Option<DesktopAction>) {
        use objc2_app_kit::NSAppearanceCustomization;
        self.panel
            .effectiveAppearance()
            .performAsCurrentDrawingAppearance(&block2::StackBlock::new(|| {
                self.render_in_appearance(top)
            }));
        self.panel.recalculateKeyViewLoop();
        if let Some(action) = focus {
            self.focus(&action);
        }
    }

    fn focus(&self, action: &DesktopAction) {
        if let Some(doc) = self.scroll.documentView() {
            let find = |command: &DesktopAction| {
                doc.subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<Button>().ok())
                    .find(|v| v.isEnabled() && v.sends(command))
            };
            let target = find(action).or_else(|| {
                let DesktopAction::Command(command) = &action else {
                    return None;
                };
                let id = command.split('/').nth(1)?;
                find(&DesktopAction::SelectProvider(id.into()))
            });
            if let Some(button) = target {
                self.panel.makeFirstResponder(Some(&button));
            }
        }
    }

    fn render_in_appearance(&self, top: f64) {
        let query = self.search.stringValue().to_string().trim().to_lowercase();
        let mtm = self.panel.mtm();
        let size = self.scroll.contentSize();
        let ko = self.ko;
        let mut page = Page::new(mtm, size, ko, self.scale);
        let choices = self.choices.borrow();
        let pending = self.pending.borrow();
        let mut entries = choices
            .iter()
            .filter_map(|c| {
                let d = coderim_contracts::provider(&c.id)?;
                self.matches(d, &query).then_some((d, c))
            })
            .collect::<Vec<_>>();
        // Use a single column when a card needs more than two lines even
        // at the standard size. Measure text with the same system font.
        let half_width = (page.width - 10.) / 2. - 58.;
        let long = |choice: &Choice| {
            if choice.detail.len() < 26 {
                return false;
            }
            let field = label(
                mtm,
                &choice.detail,
                &NSFont::systemFontOfSize(11. * self.scale),
                &NSColor::labelColor(),
            );
            field.sizeToFit();
            field.frame().size.width > half_width * 2.
        };
        let columns =
            if size.width >= 552. && self.scale <= 1.1 && !entries.iter().any(|(_, c)| long(c)) {
                2
            } else {
                1
            };
        let width = (page.width + 10.) / columns as f64 - 10.;
        // Snapshot the order at presentation. A successful add changes the
        // buttons in place, never the item under a user's pointer.
        entries.sort_by_key(|(d, _)| self.initial.contains(&d.id));
        let added = choices
            .iter()
            .filter(|c| {
                matches!(
                    c.status,
                    Status::Checking | Status::Registered | Status::Failed
                )
            })
            .count();
        let title = if ko {
            format!("제공업체 추가 · {added}개 등록됨")
        } else {
            format!("Add Provider · {added} added")
        };
        self.heading.setStringValue(&NSString::from_str(&title));
        self.heading
            .setAccessibilityLabel(Some(&NSString::from_str(&title)));
        if entries.is_empty() {
            let field = page.wrapped(
                localized(ko, "검색 결과가 없습니다.", "No matching providers."),
                14.,
                0.2,
                &NSColor::secondaryLabelColor(),
                rect(Page::PAD, 30., page.width, 26.),
            );
            field.setAlignment(NSTextAlignment::Center);
        }
        for pair in entries.chunks(columns) {
            let mut cells = Vec::new();
            let mut height: f64 = 94.;
            for (column, (d, choice)) in pair.iter().enumerate() {
                let adding = pending.contains(&d.id);
                let ready = matches!(choice.status, Status::Ready | Status::SaveFailed);
                let setup = choice.status == Status::Setup;
                let x = Page::PAD + column as f64 * (width + 10.);
                let card = NSView::new(mtm);
                color(
                    &card,
                    &NSColor::labelColor().colorWithAlphaComponent(0.06),
                    10.,
                );
                page.view.addSubview(&card);
                logo(&page.view, &d.id, x + 10., page.y + 10.);
                let title = page.wrapped(
                    d.display_name(),
                    13.,
                    0.25,
                    &NSColor::labelColor(),
                    rect(x + 46., page.y + 8., width - 58., 18. * self.scale),
                );
                let detail = if adding {
                    localized(ko, "추가 중…", "Adding…")
                } else {
                    &choice.detail
                };
                let note = page.wrapped(
                    detail,
                    11.,
                    0.,
                    &NSColor::secondaryLabelColor(),
                    rect(
                        x + 46.,
                        page.y + 10. + title.frame().size.height,
                        width - 58.,
                        16. * self.scale,
                    ),
                );
                let guide = if ko { &d.guide_ko } else { &d.guide };
                let explanation = if setup || ready {
                    guide.as_str()
                } else {
                    detail
                };
                note.setToolTip(Some(&NSString::from_str(explanation)));
                let actions = if self.scale > 1.1 { 36. } else { 26. };
                height = height
                    .max(note.frame().origin.y + note.frame().size.height - page.y + actions + 10.);
                let caption = if setup {
                    localized(ko, "설정 계속…", "Continue setup…")
                } else if ready {
                    localized(ko, "설정…", "Settings…")
                } else {
                    localized(ko, "설정 열기", "Open settings")
                };
                let action = |verb: &str, intent: DesktopAction| {
                    let button = Button::new(mtm, verb, NSRect::ZERO, Click::Send(intent), false);
                    button.setControlSize(NSControlSize::Small);
                    page.size_button(&button);
                    button.sizeToFit();
                    button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
                        "{} · {verb}",
                        d.display_name()
                    ))));
                    button.setAccessibilityHelp(Some(&NSString::from_str(explanation)));
                    button
                };
                let settings = action(caption, DesktopAction::SelectProvider(d.id.clone()));
                let primary = if ready {
                    let button = action(
                        localized(ko, "추가", "Add"),
                        DesktopAction::Command(format!("picker-add/{}", d.id)),
                    );
                    button.setEnabled(!adding);
                    Some(button)
                } else {
                    choice.retry.as_ref().map(|command| {
                        action(
                            localized(ko, "재시도", "Retry"),
                            DesktopAction::Command(command.clone()),
                        )
                    })
                };
                cells.push((card, settings, primary, x, actions));
            }
            for (card, settings, primary, x, actions) in cells {
                card.setFrame(rect(x, page.y, width, height));
                let y = page.y + height - actions - 5.;
                let mut right = x + width - 9.;
                for button in primary.iter().chain([&settings]) {
                    let w = (button.frame().size.width + 10.)
                        .max(55.)
                        .min(right - x - 8.);
                    button.setFrame(rect(right - w, y, w, actions));
                    page.view.addSubview(button);
                    right -= w + 6.;
                }
            }
            page.y += height + 8.;
        }
        page.finish(&self.scroll, top);
    }
}

impl Shell {
    pub(in super::super) fn open_picker(&self) {
        if self.settings.window.attachedSheet().is_some() || self.picker.borrow().is_some() {
            return;
        }
        let model = self.model.borrow();
        let Some(ids) = model.added_providers.as_ref() else {
            return;
        };
        let origin = self.settings.picker_origin.take();
        let initial = origin
            .as_ref()
            .map_or_else(|| ids.clone(), |s| s.initial.clone());
        let picker = Picker::new(self, initial, model.provider_choices.clone(), model.ko);
        if let Some(state) = &origin {
            picker
                .search
                .setStringValue(&NSString::from_str(&state.query));
        }
        if self.smoke {
            picker.panel.setAlphaValue(0.);
            picker.panel.setIgnoresMouseEvents(true);
        }
        // AppKit can run its sheet slide synchronously. Lay out the cards
        // before the first animated frame, then restore focus on attachment.
        picker.redraw(origin.as_ref().map_or(0., |s| s.top), None);
        self.settings
            .window
            .beginSheet_completionHandler(&picker.panel, None);
        picker.panel.makeFirstResponder(Some(&picker.search));
        if let Some(state) = origin {
            picker.focus(&DesktopAction::SelectProvider(state.provider));
        }
        self.picker.replace(Some(picker));
    }

    pub(in super::super) fn adding_provider(&self, id: &str) -> bool {
        let current = self.picker.borrow();
        let Some(picker) = current.as_ref() else {
            return false;
        };
        if !picker
            .choices
            .borrow()
            .iter()
            .any(|c| c.id == id && matches!(c.status, Status::Ready | Status::SaveFailed))
            || !picker.pending.borrow_mut().insert(id.into())
        {
            return false;
        }
        picker.update();
        true
    }

    pub(in super::super) fn picker_leaving(&self) -> bool {
        self.picker.borrow().is_some() && self.settings.picker_origin.borrow().is_some()
    }

    pub(in super::super) fn leave_picker(&self, id: &str) -> bool {
        if let Some(picker) = self.picker.borrow().as_ref() {
            // Keep the existing content in place until the engine has
            // supplied the destination. Only accept the first activation.
            if self.picker_leaving() {
                return false;
            }
            self.settings.picker_origin.replace(Some(SheetOrigin {
                query: picker.search.stringValue().to_string(),
                top: picker.scroll.documentVisibleRect().origin.y,
                initial: picker.initial.clone(),
                provider: id.to_owned(),
            }));
        }
        true
    }

    fn submit_provider_page(&self) {
        // Submit the new parent content before beginSheet/endSheet starts
        // its own animation. Otherwise the entire transition shows stale UI.
        self.settings.window.displayIfNeeded();
        objc2_quartz_core::CATransaction::flush();
    }

    pub(in super::super) fn sync_picker(&self, previous: &DesktopState, next: &DesktopState) {
        if next.section != Section::Providers || next.privacy != previous.privacy {
            self.settings.picker_origin.take();
            if next.privacy != previous.privacy
                && let Some(p) = self.picker.borrow().as_ref()
            {
                p.panel.setAlphaValue(0.);
                self.submit_provider_page();
            }
            self.close_picker();
            return;
        }
        if next.added_providers.is_some()
            && previous.selected_provider.is_some()
            && self.settings.picker_origin.borrow().is_some()
        {
            self.submit_provider_page();
            self.open_picker();
        } else if next.added_providers.is_none() {
            if self.picker.borrow().is_some() && next.selected_provider.is_some() {
                self.submit_provider_page();
            }
            self.close_picker();
        } else if let Some(picker) = self.picker.borrow().as_ref()
            && (*picker.choices.borrow() != next.provider_choices
                || !picker.pending.borrow().is_empty())
        {
            picker.pending.borrow_mut().retain(|id| {
                next.provider_choices
                    .iter()
                    .any(|c| c.id == *id && c.status == Status::Ready)
            });
            picker.choices.replace(next.provider_choices.clone());
            picker.update();
        }
    }

    pub(in super::super) fn close_picker(&self) {
        if let Some(picker) = self.picker.take() {
            picker.panel.makeFirstResponder(None);
            self.settings.window.endSheet(&picker.panel);
            picker.panel.orderOut(None);
            picker.panel.close();
            if let Some(doc) = self.settings.scroll.documentView()
                && let Some(add) = doc
                    .subviews()
                    .iter()
                    .filter_map(|v| v.downcast::<Button>().ok())
                    .find(|button| button.sends(&DesktopAction::Command("provider-picker".into())))
            {
                self.settings.window.makeFirstResponder(Some(&add));
            }
        }
    }
}

impl Button {
    // A search-field Return belongs to the input method. A focused button
    // is the only sheet control allowed to activate a card with Return.
    pub(in super::super) fn picker_return(&self, repeat: bool) -> bool {
        let Some(window) = self.window() else {
            return false;
        };
        if !self.isEnabled()
            || window
                .firstResponder()
                .and_then(|r| r.downcast::<Button>().ok())
                .is_none_or(|b| !std::ptr::eq(&*b, self))
        {
            return false;
        }
        let mut allowed = false;
        active(|shell| {
            allowed = shell
                .picker
                .borrow()
                .as_ref()
                .is_some_and(|p| p.panel == window && !composing(&p.search));
        });
        if allowed && !repeat {
            self.accessibilityPerformPress();
        }
        allowed
    }
}
