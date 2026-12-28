//! Provider IDs resolve only through the built-in catalog. The status item
//! and the app's own logo are intentionally independent of account selection.
use std::cell::RefCell;
use std::collections::HashMap;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::NSImage;
use objc2_foundation::{MainThreadMarker, NSBundle, NSSize, NSString};

type Cache = HashMap<(&'static str, u8), Option<Retained<NSImage>>>;

thread_local! {
    // AppKit's template images are shared by views on the main thread.
    static LOGOS: RefCell<Cache> = RefCell::new(HashMap::new());
}

pub(super) fn logo(_mtm: MainThreadMarker, id: &str, points: u8) -> Option<Retained<NSImage>> {
    let name = coderim_contracts::provider(id)?.logo.as_str();
    LOGOS.with(|cache| {
        cache
            .borrow_mut()
            .entry((name, points))
            .or_insert_with(|| load(name, points))
            .clone()
    })
}

fn load(name: &str, points: u8) -> Option<Retained<NSImage>> {
    if !name.ends_with(".svg") || name.contains('/') {
        return None;
    }
    let root = if super::services::bundled() {
        NSBundle::mainBundle().resourcePath()?
    } else {
        // A Cargo debug launch has no app bundle. Use only these checked-in
        // resources, never paths supplied by a provider or the current directory.
        #[cfg(debug_assertions)]
        {
            // Match apple/mac_resources.py's staging order, including the
            // glyphs shared with Windows that have no Swift SVG asset.
            let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
            let primary = source.join("Sources/CodeRim/Resources");
            let root = if primary.join("ProviderLogos").join(name).is_file() {
                primary
            } else {
                source.join("Windows/src/CodeRim.Windows/Assets")
            };
            NSString::from_str(root.to_str()?)
        }
        #[cfg(not(debug_assertions))]
        return None;
    };
    let file = NSString::from_str(&format!("{root}/ProviderLogos/{name}"));
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &file)?;
    let size = image.size();
    let edge = size.width.max(size.height);
    if edge <= 0. || !edge.is_finite() {
        return None;
    }
    let scale = f64::from(points) / edge;
    image.setSize(NSSize::new(size.width * scale, size.height * scale));
    image.setTemplate(true);
    Some(image)
}
