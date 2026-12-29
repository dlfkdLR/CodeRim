use super::*;
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSScreen, NSToolbar, NSToolbarDisplayMode,
    NSToolbarFlexibleSpaceItemIdentifier, NSToolbarItem, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectView, NSWindowToolbarStyle,
};

fn toggle_id() -> &'static NSString {
    ns_string!("CodeRim.Preview.Sidebar")
}
fn back_id() -> &'static NSString {
    ns_string!("CodeRim.Preview.Back")
}
pub(in super::super) fn toolbar_ids() -> Retained<NSArray<NSString>> {
    // SAFETY: AppKit's process-lifetime flexible-space identifier.
    NSArray::from_slice(&[toggle_id(), back_id(), unsafe {
        NSToolbarFlexibleSpaceItemIdentifier
    }])
}

pub(in super::super) fn toolbar_item(
    delegate: &Delegate,
    id: &NSString,
) -> Option<Retained<NSToolbarItem>> {
    let item = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(delegate.mtm()), id);
    let back = id == back_id();
    if !back && id != toggle_id() {
        return None;
    }
    item.setLabel(if back {
        ns_string!("Back")
    } else {
        ns_string!("Sidebar")
    });
    item.setVisibilityPriority(1100);
    item.setImage(
        NSImage::imageWithSystemSymbolName_accessibilityDescription(
            if back {
                ns_string!("chevron.backward")
            } else {
                ns_string!("sidebar.left")
            },
            None,
        )
        .as_deref(),
    );
    // SAFETY: The delegate lives until the window is detached and implements this selector.
    unsafe {
        item.setTarget(Some(delegate));
        item.setAction(Some(if back {
            sel!(codeRimBack:)
        } else {
            sel!(codeRimSidebar:)
        }));
    }
    Some(item)
}

pub(super) fn configure(window: &NSWindow, delegate: &Delegate, smoke: bool) {
    let mtm = window.mtm();
    let toolbar =
        NSToolbar::initWithIdentifier(NSToolbar::alloc(mtm), ns_string!("CodeRim.Preview.Toolbar"));
    toolbar.setDelegate(Some(ProtocolObject::from_ref(delegate)));
    toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
    window.setToolbar(Some(&toolbar));
    let name = ns_string!("CodeRim.Preview.Settings");
    let saved = !smoke && window.setFrameUsingName(name);
    if !saved {
        let mut frame = window.frame();
        frame.size = NSSize::new(980., 680.);
        window.setFrame_display(frame, false);
        window.center();
    }
    constrain(window);
    if !smoke {
        window.setFrameAutosaveName(name);
    }
}

pub(in super::super) fn constrain(window: &NSWindow) {
    let Some(screen) = window
        .screen()
        .or_else(|| NSScreen::mainScreen(window.mtm()))
    else {
        return;
    };
    let bounds = screen.visibleFrame();
    let mut frame = window.frame();
    frame.size.width = frame.size.width.min(bounds.size.width);
    frame.size.height = frame.size.height.min(bounds.size.height);
    frame.origin.x = frame.origin.x.clamp(
        bounds.origin.x,
        bounds.origin.x + (bounds.size.width - frame.size.width),
    );
    frame.origin.y = frame.origin.y.clamp(
        bounds.origin.y,
        bounds.origin.y + (bounds.size.height - frame.size.height),
    );
    if frame != window.frame() {
        window.setFrame_display(frame, true);
    }
}

pub(super) fn material(mtm: MainThreadMarker) -> Retained<NSView> {
    let view = NSVisualEffectView::new(mtm);
    view.setMaterial(NSVisualEffectMaterial::Sidebar);
    view.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    view.setAccessibilityElement(false);
    view.into_super()
}

fn tint(section: Section) -> Retained<NSColor> {
    match section {
        Section::General | Section::Information => NSColor::systemGrayColor(),
        Section::Usage => NSColor::systemBlueColor(),
        Section::Providers => NSColor::systemIndigoColor(),
        Section::Notch => NSColor::systemTealColor(),
        Section::Diagnostics => NSColor::systemPinkColor(),
    }
}

impl Settings {
    pub(in super::super) fn toggle_sidebar(&self, model: &DesktopState, delegate: &Delegate) {
        if self.window.attachedSheet().is_some() {
            return;
        }
        if self.sidebar_narrow.get() {
            let mtm = self.window.mtm();
            let menu = NSMenu::new(mtm);
            for (i, section) in Section::ALL.iter().enumerate() {
                // SAFETY: An ephemeral menu holds a weak pointer to its owning delegate.
                let item = unsafe {
                    NSMenuItem::initWithTitle_action_keyEquivalent(
                        NSMenuItem::alloc(mtm),
                        &NSString::from_str(section.title(model.ko)),
                        Some(sel!(codeRimSection:)),
                        ns_string!(""),
                    )
                };
                item.setTag(i as isize);
                item.setState(isize::from(*section == model.section));
                unsafe {
                    item.setTarget(Some(delegate));
                }
                menu.addItem(&item);
            }
            if let Some(view) = self.window.contentView() {
                menu.popUpMenuPositioningItem_atLocation_inView(
                    None,
                    NSPoint::new(64., view.bounds().size.height),
                    Some(&view),
                );
            }
            return;
        }
        self.sidebar_hidden.set(!self.sidebar_hidden.get());
        self.render(model, false);
    }

    pub(super) fn layout_sidebar(&self, model: &DesktopState, size: NSSize, scale: f64) -> f64 {
        let mtm = self.window.mtm();
        let ko = model.ko;
        let expanded = self
            .sidebar_width
            .get()
            .max(216. * (scale - 1.) + 200.)
            .min(260.);
        let compact = size.width < expanded + 452.;
        self.sidebar_narrow.set(compact);
        let hidden = self.sidebar_hidden.get();
        let width = if compact { 54. } else { expanded };
        if let Some(toolbar) = self.window.toolbar()
            && let Some(item) = toolbar.items().firstObject()
        {
            let title = if compact {
                localized(ko, "설정 섹션", "Settings sections")
            } else if hidden {
                localized(ko, "사이드바 보기", "Show Sidebar")
            } else {
                localized(ko, "사이드바 숨기기", "Hide Sidebar")
            };
            let title = NSString::from_str(title);
            item.setLabel(&title);
            item.setToolTip(Some(&title));
        }
        self.sidebar.setHidden(hidden);
        self.sidebar.setFrame(rect(0., 0., width, size.height));
        self.resize_handle
            .setFrame(rect(width - 3., 0., 6., size.height));
        self.resize_handle.setHidden(hidden || compact);
        self.sidebar.setSubviews(&NSArray::new());
        let row_h = (34. * scale).min(((size.height - 76.) / 6.).floor());
        for (i, section) in Section::ALL.iter().copied().enumerate() {
            let title = section.title(ko);
            let selected = section == model.section;
            let y = size.height - (i + 1) as f64 * row_h;
            let frame = rect(0., y, width, row_h);
            if selected {
                let inset = if compact { 6. } else { 10. };
                let backing = NSView::initWithFrame(
                    NSView::alloc(mtm),
                    rect(inset, y, width - inset * 2., row_h),
                );
                let accent = NSColor::controlAccentColor();
                color(&backing, &accent.colorWithAlphaComponent(0.20), 8.);
                self.sidebar.addSubview(&backing);
            }
            let edge = (20. * scale).min(row_h - 9.);
            let x = if compact { (width - edge) / 2. } else { 19. };
            let top = y + (row_h - edge) / 2.;
            let chip = NSView::initWithFrame(NSView::alloc(mtm), rect(x, top, edge, edge));
            color(&chip, &tint(section), 5.);
            chip.setAccessibilityElement(false);
            if let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str(symbol(section)),
                None,
            ) {
                let badge = NSImageView::imageViewWithImage(&image, mtm);
                badge.setFrame(rect(2., 2., edge - 4., edge - 4.));
                badge.setContentTintColor(Some(&NSColor::whiteColor()));
                badge.setAccessibilityElement(false);
                chip.addSubview(&badge);
            }
            self.sidebar.addSubview(&chip);
            if !compact {
                let font =
                    NSFont::systemFontOfSize_weight(13. * scale, if selected { 0.23 } else { 0. });
                let text = label(mtm, title, &font, &NSColor::labelColor());
                text.sizeToFit();
                let h = text.frame().size.height;
                text.setFrame(rect(
                    x + edge + 7.,
                    y + (row_h - h) / 2.,
                    width - edge - x - 21.,
                    h,
                ));
                text.setAccessibilityElement(false);
                self.sidebar.addSubview(&text);
            }
            let button = Button::new(
                mtm,
                title,
                frame,
                Click::Send(DesktopAction::OpenSection(section)),
                false,
            );
            button.overlay();
            button.track_fill();
            button.setAccessibilitySelected(selected);
            button.setToolTip(Some(&NSString::from_str(title)));
            self.sidebar.addSubview(&button);
        }
        let privacy = localized(ko, "화면 공유 모드", "Screen sharing mode");
        let button = Button::new(
            mtm,
            "",
            rect(7., 12., width - 14., 31.),
            Click::Send(DesktopAction::SetPrivacy(!model.privacy)),
            false,
        );
        button.setBordered(false);
        button.icon(
            if model.privacy {
                "eye.slash.fill"
            } else {
                "eye"
            },
            privacy,
        );
        if !compact {
            button.setTitle(&NSString::from_str(&format!("  {privacy}")));
            button.setImagePosition(NSCellImagePosition::ImageLeading);
            button.setFont(Some(&NSFont::systemFontOfSize(12. * scale)));
        }
        if model.privacy {
            button.setContentTintColor(Some(&NSColor::controlAccentColor()));
        }
        button.setAccessibilitySelected(model.privacy);
        self.sidebar.addSubview(&button);
        if hidden { 0. } else { width }
    }
}

const SIDEBAR_KEY: &str = "CodeRim.Preview.SidebarWidth";

pub(super) fn saved_width(smoke: bool) -> f64 {
    if smoke {
        return 216.;
    }
    let width = objc2_foundation::NSUserDefaults::standardUserDefaults()
        .doubleForKey(&NSString::from_str(SIDEBAR_KEY));
    if (200. ..=260.).contains(&width) {
        width
    } else {
        216.
    }
}

define_class!(
    // SAFETY: AppKit invokes these NSView selectors on its main thread.
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="CodeRimSidebarResize"]
    pub(super) struct Resize;
    impl Resize {
        #[unsafe(method(resetCursorRects))]
        fn cursors(&self) {
            // The replacement cursor requires macOS 15. Keep support for 14.
            #[allow(deprecated)]
            self.addCursorRect_cursor(self.bounds(), &objc2_app_kit::NSCursor::resizeLeftRightCursor());
        }
        #[unsafe(method(mouseDragged:))]
        fn drag(&self, event:&objc2_app_kit::NSEvent) {
            super::super::active(|shell| {
                let settings = &shell.settings;
                let max = (settings.window.frame().size.width - 452.).clamp(200.,260.);
                let width = event.locationInWindow().x.round().clamp(200., max);
                if settings.sidebar_width.replace(width) != width {
                    settings.render(&shell.model.borrow(),false);
                }
            });
        }
        #[unsafe(method(mouseUp:))]
        fn finish(&self, _: &objc2_app_kit::NSEvent) {
            super::super::active(|shell| {
                if !shell.smoke {
                    objc2_foundation::NSUserDefaults::standardUserDefaults().setDouble_forKey(
                        shell.settings.sidebar_width.get(), &NSString::from_str(SIDEBAR_KEY));
                }
            });
        }
    }
);

pub(super) fn handle(mtm: MainThreadMarker) -> Retained<NSView> {
    // SAFETY: designated initializer of the retained NSView subclass.
    let view: Retained<Resize> =
        unsafe { msg_send![Resize::alloc(mtm), initWithFrame:NSRect::ZERO] };
    view.setAccessibilityElement(false);
    view.into_super()
}

define_class!(
    // SAFETY: Only the natural size of this custom, main-thread toolbar view changes.
    #[unsafe(super=NSView)]
    #[thread_kind=MainThreadOnly]
    #[name="CodeRimSettingsTools"]
    #[ivars=Cell<NSSize>]
    pub(super) struct Tools;
    impl Tools {
        #[unsafe(method(intrinsicContentSize))]
        fn intrinsic(&self) -> NSSize { self.ivars().get() }
    }
);

impl Tools {
    pub(super) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let size = NSSize::new(180., 50.);
        let allocated = Self::alloc(mtm).set_ivars(Cell::new(size));
        // SAFETY: NSView receives its designated rectangle initializer.
        unsafe { msg_send![super(allocated), initWithFrame:NSRect::new(NSPoint::ZERO,size)] }
    }
    fn fit(&self, width: f64) {
        let size = NSSize::new(width.max(1.), 50.);
        if self.ivars().replace(size) != size {
            self.setFrameSize(size);
            // SAFETY: NSView's automatic layout invalidation has no arguments.
            unsafe {
                let _: () = msg_send![self, invalidateIntrinsicContentSize];
            }
        }
    }
}

impl Settings {
    pub(super) fn layout_tools(&self, model: &DesktopState, width: f64, scale: f64) {
        use coderim_presentation::usage::SearchScope;
        let ko = model.ko;
        let page = model.usage.as_ref();
        let provider = model
            .selected_provider
            .as_deref()
            .filter(|_| model.section == Section::Providers && !model.reviewing);
        let back = provider.is_some() || page.is_some_and(|p| p.can_go_back);
        let section = provider
            .and_then(coderim_contracts::provider)
            .map(|d| d.display_name())
            .or_else(|| page.and_then(|p| p.detail.as_deref()))
            .unwrap_or_else(|| model.section.title(ko));
        self.window.setTitle(&NSString::from_str(section));

        let search = searchable(model);
        let context = Some((
            model.section,
            model.privacy,
            search,
            page.map_or(0, |p| p.navigation_epoch),
        ));
        if self.search_context.replace(context) != context {
            self.end_search();
            self.empty_submitted.set(false);
        }
        let scope = search && page.is_some_and(|p| p.can_choose_scope);
        if scope {
            let sessions = localized(ko, "세션만", "Sessions");
            let usage = if width < 564. {
                localized(ko, "전체", "Usage")
            } else {
                localized(ko, "사용량 전체", "All usage")
            };
            if self.scope.numberOfItems() == 0
                || self.scope.itemTitleAtIndex(0).to_string() != sessions
                || self.scope.itemTitleAtIndex(1).to_string() != usage
            {
                self.scope.removeAllItems();
                for option in [sessions, usage] {
                    self.scope.addItemWithTitle(&NSString::from_str(option));
                }
            }
            self.scope.selectItemAtIndex(isize::from(
                page.is_some_and(|p| p.search_scope == SearchScope::Usage),
            ));
            self.scope
                .setAccessibilityLabel(Some(&NSString::from_str(localized(
                    ko,
                    "검색 범위",
                    "Search scope",
                ))));
            self.scope.setControlSize(if width < 564. {
                NSControlSize::Small
            } else {
                NSControlSize::Regular
            });
            self.scope.sizeToFit();
        }
        self.scope.setHidden(!scope);
        let scope_w = if scope {
            self.scope.frame().size.width.ceil() + 5.
        } else {
            0.
        };
        let refresh = !page.is_some_and(|u| !u.providers.is_empty())
            && provider.is_none()
            && model.section != Section::Information;
        self.refresh.setHidden(!refresh);
        self.refresh.icon(
            "arrow.clockwise",
            localized(ko, "모두 새로고침", "Refresh all"),
        );
        let room = (width - if back { 330. } else { 298. }).max(152.);
        let refresh_w = if refresh { 32. } else { 0. };
        let search_w = if search {
            (room - scope_w - refresh_w).clamp(90., 240.)
        } else {
            0.
        };
        self.tools.fit(scope_w + search_w + refresh_w + 8.);
        self.accessory.setHidden(!search && !refresh);
        self.scope
            .setFrame(rect(0., 11., (scope_w - 4.).max(0.), 28.));
        self.search.setFrame(rect(scope_w, 11., search_w, 28.));
        self.refresh
            .setFrame(rect(scope_w + search_w + 2., 11., 30., 28.));
        self.search.setHidden(!search);
        let placeholder = NSString::from_str(if page.is_some() && !scope {
            localized(ko, "사용량 전체 검색", "Search all usage")
        } else {
            localized(ko, "검색", "Search")
        });
        self.search.setPlaceholderString(Some(&placeholder));
        self.search.setAccessibilityLabel(Some(&placeholder));
        if self.search.currentEditor().is_none() {
            let query = if search { model.search.as_str() } else { "" };
            if !query.is_empty() {
                self.empty_submitted.set(false);
            }
            self.search
                .setFont(Some(&NSFont::systemFontOfSize((13. * scale).min(15.))));
            if self.search.stringValue().to_string() != query {
                self.search.setStringValue(&NSString::from_str(query));
            }
        }
        if let Some(toolbar) = self.window.toolbar() {
            for item in toolbar.items().iter() {
                let id = item.itemIdentifier();
                if *id == *back_id() {
                    let caption = NSString::from_str(localized(ko, "뒤로", "Back"));
                    item.setLabel(&caption);
                    item.setToolTip(Some(&caption));
                    item.setHidden(!back);
                }
            }
        }
    }
}
