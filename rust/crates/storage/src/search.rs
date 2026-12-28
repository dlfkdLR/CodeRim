//! Search presentation strings without normalizing database keys or changing
//! labels. Each matcher belongs to one request, on the thread that uses it.
use std::cell::RefCell;
use std::collections::HashMap;

#[cfg(target_os = "macos")]
mod apple {
    use objc2::rc::Retained;
    use objc2_foundation::NSString;

    pub(super) struct Needle(Retained<NSString>);

    impl Needle {
        pub fn new(query: &str) -> Self {
            Self(NSString::from_str(query))
        }

        pub fn contains(&self, label: &str) -> bool {
            NSString::from_str(label).localizedStandardContainsString(&self.0)
        }
    }
}

/// Display names can use localized comparison. Identifiers and machine
/// values use ASCII case folding only, even on Apple platforms.
pub struct DisplaySearch {
    query: String,
    folded: String,
    cache: RefCell<HashMap<String, bool>>,
    #[cfg(target_os = "macos")]
    native: Option<apple::Needle>,
}

impl DisplaySearch {
    pub fn new(query: &str) -> Self {
        let query = query.trim();
        Self {
            query: query.to_owned(),
            folded: query.to_lowercase(),
            cache: RefCell::default(),
            #[cfg(target_os = "macos")]
            native: None,
        }
    }

    /// Desktop requests opt into system matching for user-facing labels.
    /// Construct it on the read worker so a native object never crosses threads.
    pub fn localized(query: &str) -> Self {
        #[cfg(target_os = "macos")]
        {
            let mut search = Self::new(query);
            if !search.is_empty() {
                search.native = Some(apple::Needle::new(search.query()));
            }
            search
        }
        #[cfg(not(target_os = "macos"))]
        Self::new(query)
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    pub fn is_date(&self) -> bool {
        !self.is_empty()
            && self
                .query
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'-' | b':' | b' '))
    }

    pub fn matches_id(&self, id: &str) -> bool {
        self.is_empty()
            || id
                .as_bytes()
                .windows(self.query.len())
                .any(|part| part.eq_ignore_ascii_case(self.query.as_bytes()))
    }

    pub fn matches(&self, label: &str) -> bool {
        if self.is_empty() {
            return true;
        }
        if label.is_ascii() && self.query.is_ascii() {
            return self.matches_id(label);
        }
        if let Some(hit) = self.cache.borrow().get(label) {
            return *hit;
        }
        let hit = self.compare_label(label);
        // A single dashboard query can encounter the same title thousands
        // of times. Bound both the number and the size of retained strings.
        let mut cache = self.cache.borrow_mut();
        if cache.len() < 1024 && label.len() <= 640 {
            cache.insert(label.to_owned(), hit);
        }
        hit
    }

    fn compare_label(&self, label: &str) -> bool {
        #[cfg(target_os = "macos")]
        if let Some(native) = &self.native {
            return native.contains(label);
        }
        label.to_lowercase().contains(&self.folded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_matching_never_changes_the_meaning_of_an_id() {
        let apple = cfg!(target_os = "macos");
        for (label, query, hit) in [
            ("Résumé review", "resume", apple),
            ("Cafe\u{301} notes", "café", apple),
            ("가격 분석", "가격", apple),
            ("ＡＰＩ limit", "api", false),
            ("CodeRim", "coderim", true),
            ("한도 분석", "분석", true),
            ("Alpha", "Beta", false),
        ] {
            let search = DisplaySearch::localized(query);
            assert_eq!(search.matches(label), hit, "{label}");
            assert_eq!(search.matches(label), hit);
        }
        assert!(!DisplaySearch::new("resume").matches("résumé"));
        assert!(!DisplaySearch::localized("resume").matches_id("résumé"));
        assert!(!DisplaySearch::localized("K").matches_id("key"));
        assert!(!DisplaySearch::localized("É").matches_id("clé"));
        assert!(DisplaySearch::localized("É").matches_id("CLÉ"));
        assert!(DisplaySearch::new(" aB1 ").matches_id("X-Ab123"));
        assert!(DisplaySearch::new(" \t ").matches(""));
        assert!(DisplaySearch::new("").matches_id(""));
    }
}
