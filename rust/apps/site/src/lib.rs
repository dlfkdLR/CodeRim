//! Local provider filtering. The browser passes Unicode scalar values to
//! the Wasm boundary. No memory addresses or allocated values cross it.
#![deny(unsafe_code)]

#[derive(Default)]
pub struct Search {
    query: String,
    candidate: String,
    paid_only: bool,
    overflow: bool,
}
impl Search {
    pub fn reset(&mut self, paid_only: bool) {
        self.paid_only = paid_only;
        self.query.clear();
        self.overflow = false;
    }

    pub fn push(&mut self, c: char) {
        if self.query.len() < 480 {
            self.query.push(c.to_ascii_lowercase());
        } else {
            self.overflow = true;
        }
    }

    pub fn candidate(&mut self, c: char) {
        if self.candidate.len() < 480 {
            self.candidate.push(c.to_ascii_lowercase());
        }
    }

    pub fn matches(&mut self, paid: bool) -> bool {
        let yes = !self.overflow
            && (!self.paid_only || paid)
            && self.candidate.contains(self.query.trim());
        self.candidate.clear();
        yes
    }
}

#[cfg(target_family = "wasm")]
#[allow(unsafe_code)] // Rust 2024 requires this for the four unique export names.
mod browser {
    use super::Search;
    use std::cell::RefCell;

    thread_local!(static FILTER: RefCell<Search> = RefCell::default());

    #[unsafe(no_mangle)]
    pub extern "C" fn coderim_query(paid_only: u32) {
        FILTER.with_borrow_mut(|s| s.reset(paid_only != 0));
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn coderim_key(code: u32) {
        FILTER.with_borrow_mut(|s| {
            s.push(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn coderim_value(code: u32) {
        FILTER.with_borrow_mut(|s| {
            s.candidate(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C" fn coderim_matches(paid: u32) -> u32 {
        FILTER.with_borrow_mut(|s| u32::from(s.matches(paid != 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_names_and_billing_intersect_and_rows_do_not_bleed() {
        let mut s = Search::default();
        for (text, paid, count) in [
            ("", false, 70),
            ("", true, 3),
            ("BeDrOcK", true, 1),
            (" GeMiNi ", false, 2),
            ("opencode", false, 2),
            ("opencode", true, 0),
            ("한글", false, 0),
        ] {
            s.reset(paid);
            for ch in text.chars() {
                s.push(ch);
            }
            let hits = coderim_contracts::catalog()
                .iter()
                .filter(|d| {
                    for ch in format!("{} {}", d.display_name(), d.id).chars() {
                        s.candidate(ch);
                    }
                    s.matches(d.paid)
                })
                .count();
            assert_eq!(hits, count);
        }
    }
}
