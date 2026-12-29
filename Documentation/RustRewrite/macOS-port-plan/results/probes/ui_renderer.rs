// Built in the isolated copy. All AppKit windows remain off screen.
use super::*;
use objc2_app_kit::NSScrollerStyle;
pub fn verify_layout(
    frames: &[DesktopState],
    extras: &[(&str, DesktopState)],
) -> Result<(), String> {
    use super::super::{
        Delegate,
        settings::{Accounts, DeferredSettings, Picker},
    };
    use objc2_app_kit::{NSApplication, NSButton};
    use objc2_foundation::NSString;
    let mtm = MainThreadMarker::new().ok_or("main")?;
    let _app = NSApplication::sharedApplication(mtm);
    for service in coderim_contracts::catalog() {
        require(
            crate::native::brand::logo(mtm, &service.id, 20).is_some(),
            &format!("Missing provider artwork for {}", service.id),
        )?;
    }
    let delegate = Delegate::new(mtm);
    let s = DeferredSettings::new(&delegate, true);
    let root = s.window.contentView().unwrap();
    let accounts = Accounts::new(mtm, &delegate);
    let wanted = std::env::var("CODERIM_UI_VIEWS").unwrap();
    let wanted: std::collections::BTreeSet<_> = wanted.split('|').collect();
    let images = std::env::var("CODERIM_UI_IMAGES").unwrap();
    let images: std::collections::BTreeSet<_> = images.split('|').collect();
    let mut counter = 0;
    for (lang, dark) in [("en", true), ("ko", false), ("en", false), ("ko", true)] {
        let theme = if dark { "dark" } else { "light" };
        let style = unsafe {
            if dark {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        s.window
            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
        accounts
            .window
            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
        for (width, height, scale) in [
            (980., 680., 1.),
            (840., 560., 1.),
            (464., 380., 1.),
            (980., 628., 1.),
            (840., 508., 1.),
            (464., 380., 1.5),
        ] {
            if (lang == "ko") == dark && (width != 980. || height != 680.) {
                continue;
            }
            if lang == "ko"
                && ((width == 840. && height != 560.) || (width == 980. && height != 680.))
            {
                continue;
            }
            let suffix = format!("{width}-{height}-{lang}-{theme}-{}", scale * 100.);
            s.scroll.setScrollerStyle(if width == 464. {
                NSScrollerStyle::Legacy
            } else {
                NSScrollerStyle::Overlay
            });
            s.window.setContentSize(NSSize::new(width, height));
            let mut base: Vec<_> = frames
                .iter()
                .filter(|m| m.ko == (lang == "ko"))
                .map(|m| (format!("{:?}", m.section).to_lowercase(), m))
                .collect();
            if lang == "en" && dark {
                base.extend(
                    extras
                        .iter()
                        .filter(|(label, _)| !matches!(*label, "token" | "controls" | "close"))
                        .map(|(l, m)| (l.to_string(), m)),
                );
            }
            for (label, m) in base {
                autoreleasepool(|_| -> Result<(), String> {
                    let id = format!("{label}-{suffix}");
                    if !wanted.contains(id.as_str())
                        && !matches!(label.as_str(), "account" | "picker")
                    {
                        return Ok(());
                    }
                    if label == "account" {
                        if width != 980. || height != 680. {
                            return Ok(());
                        }
                        let many = repeated_accounts();
                        for ((w, h), prefix, m) in [(560., 400.), (500., 300.)]
                            .into_iter()
                            .flat_map(|size| [(size, "account", m), (size, "accounts", &many)])
                        {
                            let name = format!("{prefix}-{w}.png");
                            if !images.contains(name.as_str()) {
                                continue;
                            }
                            accounts.window.setContentSize(NSSize::new(w, h));
                            accounts.render(m, true);
                            let r = accounts.window.contentView().unwrap();
                            r.layoutSubtreeIfNeeded();
                            assert!(!accounts.window.isVisible());
                            let doc = accounts.scroll.documentView().unwrap();
                            println!(
                                "PANEL\t{name}\t{w}\t{h}\t{}\t{}",
                                accounts.scroll.contentSize().height,
                                doc.bounds().size.height
                            );
                            capture(&r, &name)?;
                        }
                        return Ok(());
                    }
                    if label == "picker" {
                        if (width != 980. || height != 680.) && (width != 464. || scale != 1.) {
                            return Ok(());
                        }
                        let picker = Picker::fixture(
                            &s.window,
                            &delegate,
                            m.added_providers.clone().unwrap(),
                            m.provider_choices.clone(),
                            false,
                        );
                        picker
                            .panel
                            .setAppearance(NSAppearance::appearanceNamed(style).as_deref());
                        for query in ["", "aws", "xyznonexistent", "codex"] {
                            let name = format!("picker-{width}-{query}.png");
                            if !images.contains(name.as_str()) {
                                continue;
                            }
                            picker.search.setStringValue(&NSString::from_str(query));
                            picker.render();
                            let r = picker.panel.contentView().unwrap();
                            r.layoutSubtreeIfNeeded();
                            assert!(!picker.panel.isVisible());
                            capture(&r, &format!("picker-{width}-{query}.png"))?;
                            let page = picker.scroll.documentView().unwrap();
                            println!(
                                "PANEL\t{name}\t{}\t{}\t{}\t{}",
                                r.bounds().size.width,
                                r.bounds().size.height,
                                picker.scroll.contentSize().height,
                                page.bounds().size.height
                            );
                            for item in page.subviews().iter() {
                                if let Some(button) = item.downcast_ref::<NSButton>() {
                                    let rect = button.frame();
                                    println!(
                                        "CARD\t{name}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{}",
                                        rect.origin.x,
                                        rect.origin.y,
                                        rect.size.width,
                                        rect.size.height,
                                        button
                                            .accessibilityLabel()
                                            .unwrap_or_else(|| button.title())
                                    );
                                }
                            }
                        }
                        return Ok(());
                    }
                    s.render_scaled(m, true, scale);
                    root.layoutSubtreeIfNeeded();
                    assert!(!s.window.isVisible());
                    let page = s.scroll.documentView().unwrap();
                    let f = s.scroll.frame();
                    let v = s.scroll.contentSize();
                    println!(
                        "VIEW\t{id}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                        s.window.frame().size.width,
                        s.window.frame().size.height,
                        root.bounds().size.width,
                        root.bounds().size.height,
                        s.window.contentLayoutRect().size.height,
                        f.origin.x,
                        f.origin.y,
                        f.size.width,
                        f.size.height,
                        v.width,
                        v.height,
                        page.bounds().size.height
                    );
                    for (depth, owner) in
                        [("root", &*root), ("page", &*page), ("sidebar", &*s.sidebar)]
                    {
                        for child in owner.subviews().iter().filter(|c| !c.isHidden()) {
                            let rect = child.frame();
                            let mut need = 0.;
                            let mut measured = "".to_string();
                            let (kind, text) =
                                if let Some(field) = child.downcast_ref::<NSTextField>() {
                                    need = field
                                        .sizeThatFits(NSSize::new(rect.size.width, 10000.))
                                        .height;
                                    ("text", field.stringValue().to_string())
                                } else if let Some(b) = child.downcast_ref::<NSButton>() {
                                    measured = format!(
                                        "{:.1}",
                                        b.sizeThatFits(NSSize::new(3000., 100.)).width
                                    );
                                    (
                                        "button",
                                        b.accessibilityLabel()
                                            .map(|s| s.to_string())
                                            .unwrap_or(b.title().to_string()),
                                    )
                                } else {
                                    ("other", String::new())
                                };
                            println!(
                                "ITEM\t{id}\t{depth}\t{kind}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{need:.1}\t{measured}\t{}",
                                rect.origin.x,
                                rect.origin.y,
                                rect.size.width,
                                rect.size.height,
                                text.replace(['\n', '\t'], " ")
                            );
                        }
                    }
                    if images.contains(format!("{id}.png").as_str()) {
                        capture(&root, &format!("{id}.png"))?;
                    }
                    let clip = s.scroll.contentView();
                    let end = (page.bounds().size.height - v.height).max(0.);
                    for suffix in ["s520", "s1090", "s1660", "end"] {
                        let name = format!("{id}-{suffix}.png");
                        if !images.contains(name.as_str()) {
                            continue;
                        }
                        let target = suffix
                            .strip_prefix('s')
                            .and_then(|s| s.parse::<f64>().ok())
                            .unwrap_or(end)
                            .min(end);
                        clip.scrollToPoint(NSPoint::new(0., target));
                        s.scroll.reflectScrolledClipView(&clip);
                        root.layoutSubtreeIfNeeded();
                        println!(
                            "SCROLL\t{name}\t{:.1}\t{:.1}\t{:.1}",
                            target,
                            s.scroll.documentVisibleRect().origin.y,
                            end
                        );
                        capture(&root, &name)?;
                    }
                    counter += 1;
                    Ok(())
                })?;
            }
        }
    }
    assert_eq!(counter, wanted.len());
    s.close();
    accounts.close();
    println!("DONE {counter}");
    Ok(())
}

fn repeated_accounts() -> DesktopState {
    use coderim_presentation::DesktopAction as Action;
    let mut sample = DesktopState {
        section: Section::Usage,
        status: "Profile references stay in this Mac’s Keychain.".into(),
        ..Default::default()
    };
    let mut rows = Vec::new();
    let choice = |title: &str, detail: &str, id: &str| Row {
        title: title.into(),
        detail: detail.into(),
        action: Some(Action::Command(id.into())),
    };
    for index in 0..12 {
        for name in [
            "account-launch",
            "account-login",
            "account-view",
            "account-switch",
            "account-remove",
        ] {
            rows.push(choice(
                name,
                &format!("Sample user · Workspace {}", index + 1),
                &format!("{name}/{index}"),
            ));
        }
    }
    rows.push(choice("Save", "Verify before saving", "account-save"));
    rows.push(choice("Sign in", "Official CLI", "account-new"));
    rows.push(choice("Add profile", "CODEX_HOME", "account-add"));
    sample.accounts = Some(coderim_presentation::AccountPanel {
        provider: "codex".into(),
        rows,
        busy: false,
        reviewing: false,
    });
    sample
}
