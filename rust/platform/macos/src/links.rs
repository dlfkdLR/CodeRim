//! Validate the small set of destinations allowed by desktop commands.
//! Inputs are validated again at the last boundary before NSWorkspace.
use url::Url;

fn canonical_thread(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

pub(super) fn permitted(value: &str) -> bool {
    if coderim_presentation::sign_in_destination(value) {
        return true;
    }
    if value.len() > 2048
        || value.chars().any(|c| c.is_whitespace() || c.is_control())
        || value.contains(['\\', '%'])
    {
        return false;
    }
    if matches!(
        value,
        "x-apple.systempreferences:com.apple.LoginItems-Settings.extension"
            | "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
            | "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
    ) {
        return true;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    let path = url.path();
    match (url.scheme(), url.host_str()) {
        ("https", Some("github.com")) => {
            path == "/dlfkdLR/CodeRim" || path.starts_with("/dlfkdLR/CodeRim/")
        }
        ("https", Some("dlfkdlr.github.io")) => path == "/CodeRim" || path.starts_with("/CodeRim/"),
        ("codex", Some("threads")) => path.strip_prefix('/').is_some_and(canonical_thread),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_cannot_choose_arbitrary_url_schemes_or_hosts() {
        for ok in [
            "codex://threads/9dbdfeab-d89c-4ede-8022-5068cf5a50b0",
            "https://github.com/dlfkdLR/CodeRim/releases",
            "https://dlfkdLR.github.io/CodeRim/",
            "x-apple.systempreferences:com.apple.LoginItems-Settings.extension",
        ] {
            assert!(permitted(ok), "{ok}");
        }
        for invalid in [
            "file:///Users/test",
            "https://elsewhere.invalid",
            "https://github.com/dlfkdLR/CodeRimClone",
            "https://github.com/dlfkdLR/CodeRim/../../example",
            "https://github.com@elsewhere.invalid/dlfkdLR/CodeRim",
            "codex://threads/hello",
            "codex://threads/9dbdfeab-d89c-4ede-8022-5068cf5a50b0?command=close",
            "x-apple.systempreferences:some-other-pane",
        ] {
            assert!(!permitted(invalid), "{invalid}");
        }
    }
}
