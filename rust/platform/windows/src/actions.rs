//! Portable policies shared by the native adapters and host-side tests.
use qrcode::{Color, QrCode};
use url::Url;

pub(crate) fn destination(value: &str) -> bool {
    if coderim_presentation::sign_in_destination(value) {
        return true;
    }
    if value.len() > 2048
        || !value.is_ascii()
        || value.contains(['%', '\\', '"', '\'', '?', '#', '@'])
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
        || value.split('/').any(|part| matches!(part, "." | ".."))
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return false;
    }
    let path = url.path();
    match (url.scheme(), url.host_str()) {
        ("https", Some("github.com")) if value.starts_with("https://") => {
            path == "/dlfkdLR/CodeRim" || path.starts_with("/dlfkdLR/CodeRim/")
        }
        ("https", Some("dlfkdlr.github.io")) if value.starts_with("https://") => {
            path == "/CodeRim" || path.starts_with("/CodeRim/")
        }
        ("codex", Some("threads")) => value.strip_prefix("codex://threads/").is_some_and(|id| {
            id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| match i {
                    8 | 13 | 18 | 23 => b == b'-',
                    _ => b.is_ascii_hexdigit(),
                })
        }),
        _ => false,
    }
}

#[derive(PartialEq, Debug)]
pub(crate) enum LoginChange {
    Keep,
    Add,
    Remove,
    Foreign,
}

/// Start the GUI by its package identity. The protected installation path
/// changes with every Store update. The migration lab and the installed
/// product must never acquire a preview registration.
pub(crate) fn msix_command(family: &str) -> Option<Vec<u16>> {
    let publisher = family.strip_prefix("CodeRim.Rust.Preview.LocalTest_")?;
    if publisher.len() != 13 || !publisher.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    Some(
        format!(r"explorer.exe shell:AppsFolder\{family}!CodeRim")
            .encode_utf16()
            .chain([0])
            .collect(),
    )
}

pub(crate) fn login_change(own: &[u16], current: Option<&[u16]>, checked: bool) -> LoginChange {
    match (current, checked) {
        (Some(value), _) if own != value => LoginChange::Foreign,
        (Some(_), false) => LoginChange::Remove,
        (None, true) => LoginChange::Add,
        _ => LoginChange::Keep,
    }
}

pub(crate) struct Matrix {
    size: usize,
    cells: Vec<Color>,
}

impl Matrix {
    pub fn new(payload: &str) -> Option<Self> {
        if payload.is_empty() || payload.len() > 2331 || payload.contains('\0') {
            return None;
        }
        let encoded = QrCode::new(payload.as_bytes()).ok()?;
        Some(Self {
            size: encoded.width(),
            cells: encoded.into_colors(),
        })
    }

    pub fn width(&self) -> usize {
        self.size + 8
    }

    /// Four modules of quiet zone are part of the rendered matrix.
    pub fn dark(&self, x: usize, y: usize) -> bool {
        (4..self.size + 4).contains(&x)
            && (4..self.size + 4).contains(&y)
            && self.cells[(y - 4) * self.size + (x - 4)] == Color::Dark
    }
}

impl Drop for Matrix {
    fn drop(&mut self) {
        self.cells.fill(Color::Light);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_only_official_pages_and_exact_thread_routes() {
        for url in [
            "https://dlfkdLR.github.io/CodeRim/",
            "https://github.com/dlfkdLR/CodeRim/releases",
            "codex://threads/9dbdfeab-d89c-4ede-8022-5068cf5a50b0",
        ] {
            assert!(destination(url), "{url}");
        }
        for url in [
            "http://github.com/dlfkdLR/CodeRim",
            "https://dlfkdlr.github.io/CodeRimClone",
            "file://test",
            "https://example.invalid",
            "https://github.com@elsewhere.invalid/dlfkdLR/CodeRim",
            "https://github.com/dlfkdLR/CodeRim/../other",
            "https://github.com/dlfkdLR/CodeRim/%2e%2e",
            "codex://threads/unknown",
            "codex://threads/9dbdfeab-d89c-4ede-8022-5068cf5a50b0?extra=1",
        ] {
            assert!(!destination(url), "{url}");
        }
    }

    #[test]
    fn startup_only_changes_the_owned_value() {
        use LoginChange::*;
        assert_eq!(login_change(&[1], None, true), Add);
        assert_eq!(login_change(&[1], Some(&[1]), true), Keep);
        assert_eq!(login_change(&[1], Some(&[1]), false), Remove);
        assert_eq!(login_change(&[1], None, false), Keep);
        for enabled in [false, true] {
            assert_eq!(login_change(&[1], Some(&[2]), enabled), Foreign);
        }
    }

    #[test]
    fn store_startup_targets_the_preview_gui_and_preserves_other_installations() {
        const FAMILY: &str = "CodeRim.Rust.Preview.LocalTest_abcd1234efghi";
        let own = msix_command(FAMILY).unwrap();
        assert_eq!(
            String::from_utf16(&own[..own.len() - 1]).unwrap(),
            r"explorer.exe shell:AppsFolder\CodeRim.Rust.Preview.LocalTest_abcd1234efghi!CodeRim"
        );
        assert_eq!(own.last(), Some(&0));
        assert!(own.len() <= 261);
        assert_eq!(login_change(&own, None, true), LoginChange::Add);
        assert_eq!(login_change(&own, Some(&own), true), LoginChange::Keep);
        assert_eq!(login_change(&own, Some(&own), false), LoginChange::Remove);
        let other = msix_command("CodeRim.Rust.Preview.LocalTest_1234abcdefghi").unwrap();
        let msi: Vec<_> = "\"C:\\Synthetic\\CodeRim.exe\"\0".encode_utf16().collect();
        for previous in [other, msi] {
            for enable in [false, true] {
                assert_eq!(
                    login_change(&own, Some(&previous), enable),
                    LoginChange::Foreign
                );
            }
        }
        for family in [
            "CodeRim_abcd1234efghi",
            "CodeRim.Rust.Preview.LocalTest_",
            "CodeRim.Rust.Preview.LocalTest_a bcd1234efgh",
            "CodeRim.Rust.Preview.LocalTest_abcd1234efghi!CodeRimCLI",
        ] {
            assert!(msix_command(family).is_none());
        }
    }

    #[test]
    fn pairing_matrix_has_a_quiet_zone_and_rejects_oversize_input() {
        let qr = Matrix::new("coderim://pair/synthetic").unwrap();
        let n = qr.width();
        assert!(n >= 29 && qr.dark(4, 4));
        for x in 0..n {
            for y in [0, 1, 2, 3, n - 4, n - 3, n - 2, n - 1] {
                assert!(!qr.dark(x, y));
                assert!(!qr.dark(y, x));
            }
        }
        assert!(Matrix::new("").is_none());
        assert!(Matrix::new("abc\0def").is_none());
        assert!(Matrix::new(&"a".repeat(3000)).is_none());
    }
}
