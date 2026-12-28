//! Closed, read-only routes shared by the macOS widget producer and host.
//! Only catalog identifiers are permitted. Never forward a URL to Command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Limits,
    History,
    Today,
}

const PAGES: &[(Page, &str)] = &[
    (Page::Overview, "overview"),
    (Page::Limits, "limits"),
    (Page::History, "history"),
    (Page::Today, "today"),
];

pub const USAGE: &str = "coderim-preview://usage";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub page: Page,
    pub provider: String,
}

impl Route {
    pub fn url(&self) -> String {
        let path = PAGES.iter().find(|(page, _)| *page == self.page).unwrap().1;
        format!("{USAGE}/{path}/{}", self.provider)
    }

    pub fn parse(input: &str, known: impl FnOnce(&str) -> bool) -> Option<Self> {
        let rest = input.strip_prefix(USAGE)?.strip_prefix('/')?;
        let (path, id) = rest.split_once('/')?;
        let &(page, _) = PAGES.iter().find(|(_, name)| *name == path)?;
        if id.is_empty()
            || !id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || !known(id)
        {
            return None;
        }
        Some(Self {
            page,
            provider: id.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_are_exact_and_have_no_untrusted_components() {
        for &(page, _) in PAGES {
            let value = Route {
                page,
                provider: "gemini-cli".into(),
            };
            assert_eq!(
                Route::parse(&value.url(), |id| id == "gemini-cli"),
                Some(value)
            );
        }
        for tail in [
            "",
            "/",
            "/limits",
            "/limits/",
            "/limits/codex/extra",
            "/limits/../codex",
            "/overview/claude?account=company",
            "/today/claude#quit",
            "/limits/%63odex",
            "/limits/Codex",
            "/limits/a@b",
            "/history/foo.bar",
            "/command/quit",
            "@evil/limits/codex",
        ] {
            assert!(Route::parse(&format!("{USAGE}{tail}"), |_| true).is_none());
        }
        assert!(Route::parse("coderim-preview://usage/limits/unknown", |_| false).is_none());
    }
}
