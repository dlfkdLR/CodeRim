use crate::{Architecture, Error, Result, Version, digest, open_regular, valid_lower_hex};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Seek, path::Path, time::Duration};

/// Existing Windows installer release key, shared with InstallerUpdates.cs.
/// The environment, command line and release metadata cannot supply a new trust anchor.
pub const PUBLIC_KEY: &str = "QzPdedAiOhC1Go03slQo9j+4TNqvw62c+3OYX10/mik=";
pub const MAX_INSTALLER: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InstallerManifest {
    pub schema: u8,
    pub product: String,
    pub version: String,
    pub architecture: Architecture,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

impl InstallerManifest {
    pub fn filename(version: Version, arch: Architecture) -> String {
        format!("CodeRim-Windows-{version}-{}-Setup.msi", arch.name())
    }

    fn validate(&self, arch: Architecture, current: Version) -> Result<Version> {
        if self.schema != 1 || self.product != "CodeRim.Windows" {
            return Err(Error::Metadata);
        }
        let version = self.version.parse::<Version>()?;
        if version <= current || self.architecture != arch {
            return Err(Error::Version);
        }
        if self.file != Self::filename(version, arch) || !valid_lower_hex(&self.sha256, 64) {
            return Err(Error::Metadata);
        }
        if !(1..=MAX_INSTALLER).contains(&self.size) {
            return Err(Error::Size);
        }
        Ok(version)
    }
}

pub(crate) fn publisher() -> Result<VerifyingKey> {
    let bytes = STANDARD.decode(PUBLIC_KEY).map_err(|_| Error::Publisher)?;
    let key = VerifyingKey::from_bytes(&bytes.try_into().map_err(|_| Error::Publisher)?)
        .map_err(|_| Error::Publisher)?;
    Ok(key)
}

pub(crate) fn check_document(raw: &[u8], signature: &[u8], key: VerifyingKey) -> Result<()> {
    if !(1..=4096).contains(&raw.len()) || !(1..=128).contains(&signature.len()) {
        return Err(Error::Size);
    }
    let bytes = STANDARD
        .decode(signature.trim_ascii())
        .map_err(|_| Error::Publisher)?;
    let sig = Signature::from_slice(&bytes).map_err(|_| Error::Publisher)?;
    // Preserve the original bytes, including any trailing newline.
    key.verify_strict(raw, &sig).map_err(|_| Error::Publisher)?;
    Ok(())
}

/// Only verified, strictly newer MSI releases can construct this type.
#[derive(Debug)]
pub struct Authorization {
    manifest: InstallerManifest,
    version: Version,
}

impl Authorization {
    pub fn verify(
        raw: &[u8],
        signature: &[u8],
        arch: Architecture,
        current: Version,
    ) -> Result<Self> {
        let key = publisher()?;
        Self::verify_signed(raw, signature, arch, current, key)
    }

    fn verify_signed(
        raw: &[u8],
        signature: &[u8],
        arch: Architecture,
        current: Version,
        key: VerifyingKey,
    ) -> Result<Self> {
        check_document(raw, signature, key)?;
        let manifest: InstallerManifest =
            serde_json::from_slice(raw).map_err(|_| Error::Metadata)?;
        let version = manifest.validate(arch, current)?;
        Ok(Self { manifest, version })
    }

    pub fn filename(&self) -> &str {
        &self.manifest.file
    }
    pub fn version(&self) -> Version {
        self.version
    }

    /// Return the exact open file that was measured. The native worker retains
    /// this read-only, non-delete-sharing handle through Windows Installer startup.
    pub fn open_installer(&self, directory: &Path) -> Result<File> {
        crate::plain(directory, true)?;
        let mut file = open_regular(&directory.join(&self.manifest.file), MAX_INSTALLER)?;
        if file.metadata()?.len() != self.manifest.size
            || digest(&mut file, self.manifest.size)? != self.manifest.sha256
        {
            return Err(Error::Integrity);
        }
        file.rewind()?;
        Ok(file)
    }
}

pub fn valid_operation(id: &str) -> bool {
    valid_lower_hex(id, 32)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Consent {
    Wait,
    Cancelled,
    ParentStillRunning,
    Proceed,
}

/// Cancellation has priority over an overlapping process exit. The worker
/// calls this only after identifying the original process by path and start time.
pub fn consent(elapsed: Duration, confirmed: bool, cancelled: bool, exited: bool) -> Consent {
    if cancelled || (exited && !confirmed) {
        return Consent::Cancelled;
    }
    if elapsed >= Duration::from_secs(60) {
        return Consent::ParentStillRunning;
    }
    if confirmed && exited {
        Consent::Proceed
    } else {
        Consent::Wait
    }
}

/// An explicitly confirmed update still requires a clean engine shutdown.
/// Closing the window without confirmation or a failed writer flush never
/// authorizes file replacement.
pub fn parent_consent(
    elapsed: Duration,
    confirmed: bool,
    cancelled: bool,
    exit_code: Option<u32>,
) -> Result<Consent> {
    let action = consent(elapsed, confirmed, cancelled, exit_code.is_some());
    if action == Consent::Proceed && exit_code != Some(0) {
        return Err(Error::Recovery);
    }
    Ok(action)
}

/// Numeric values match the existing Windows MsiUpdateStatus contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InstallOutcome {
    Applied = 0,
    RebootRequired = 1,
    Cancelled = 2,
    Busy = 3,
    FailedRestored = 4,
    RecoveryRequired = 5,
    ParentStillRunning = 6,
}

/// Windows Installer exit codes alone never prove a successful installation
/// or rollback. The caller compares its registered product and exact file set.
pub fn classify(code: i32, old_verified: bool, new_verified: bool) -> InstallOutcome {
    use InstallOutcome::*;
    match code {
        0 if new_verified && !old_verified => Applied,
        0 => RecoveryRequired,
        3010 | 1641 => RebootRequired,
        _ if !old_verified || new_verified => RecoveryRequired,
        1618 => Busy,
        1602 => Cancelled,
        _ => FailedRestored,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    use std::fs;

    const ARCH: Architecture = Architecture::Arm64;
    const CURRENT: Version = Version(2, 1, 41);

    fn payload() -> InstallerManifest {
        InstallerManifest {
            schema: 1,
            product: "CodeRim.Windows".into(),
            version: "2.1.42".into(),
            architecture: ARCH,
            file: "CodeRim-Windows-2.1.42-arm64-Setup.msi".into(),
            size: 7,
            sha256: digest(&b"fixture"[..], 7).unwrap(),
        }
    }

    fn signed(raw: &[u8]) -> (VerifyingKey, String) {
        let key = SigningKey::from_bytes(&[42; 32]);
        (
            key.verifying_key(),
            STANDARD.encode(key.sign(raw).to_bytes()),
        )
    }

    #[test]
    fn authenticity_and_exact_file_are_both_required() {
        let item = payload();
        let bytes = serde_json::to_vec(&item).unwrap();
        let (key, sig) = signed(&bytes);
        let verify =
            |raw: &[u8]| Authorization::verify_signed(raw, sig.as_bytes(), ARCH, CURRENT, key);
        // A correctly signed synthetic fixture never authenticates as a real release.
        assert!(matches!(
            Authorization::verify(&bytes, sig.as_bytes(), ARCH, CURRENT),
            Err(Error::Publisher)
        ));
        let mut changed = bytes.clone();
        changed.push(b' ');
        assert!(matches!(verify(&changed), Err(Error::Publisher)));
        let verified = verify(&bytes).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(&item.file);
        assert!(verified.open_installer(temp.path()).is_err());
        fs::write(&path, b"fixture").unwrap();
        let mut lease = verified.open_installer(temp.path()).unwrap();
        assert_eq!(lease.stream_position().unwrap(), 0);
        drop(lease);
        fs::write(&path, b"unknown").unwrap();
        assert!(matches!(
            verified.open_installer(temp.path()),
            Err(Error::Integrity)
        ));
        assert_eq!(fs::read(path).unwrap(), b"unknown");
    }

    #[test]
    fn signed_structure_still_has_to_match_the_expected_release() {
        let check = |raw: &[u8]| {
            let (key, signature) = signed(raw);
            assert!(
                Authorization::verify_signed(raw, signature.as_bytes(), ARCH, CURRENT, key)
                    .is_err()
            );
        };
        for bad in [
            InstallerManifest {
                schema: 2,
                ..payload()
            },
            InstallerManifest {
                product: "other".into(),
                ..payload()
            },
            InstallerManifest {
                version: "2.1.41".into(),
                ..payload()
            },
            InstallerManifest {
                version: "2.1.40".into(),
                ..payload()
            },
            InstallerManifest {
                architecture: Architecture::X64,
                ..payload()
            },
            InstallerManifest {
                file: "other.msi".into(),
                ..payload()
            },
            InstallerManifest {
                size: 0,
                ..payload()
            },
            InstallerManifest {
                size: MAX_INSTALLER + 1,
                ..payload()
            },
            InstallerManifest {
                sha256: "Z".repeat(64),
                ..payload()
            },
        ] {
            check(&serde_json::to_vec(&bad).unwrap());
        }
        let text = serde_json::to_string(&payload()).unwrap();
        check(text.replacen('{', r#"{"version":"2.1.43","#, 1).as_bytes());
        check(text.replacen('{', r#"{"path":"other","#, 1).as_bytes());
        check(&vec![b' '; 4097]);
    }

    #[test]
    fn cancellation_and_process_boundaries() {
        let t = Duration::from_millis(575);
        assert_eq!(consent(t, true, false, false), Consent::Wait);
        assert_eq!(consent(t, false, false, true), Consent::Cancelled);
        assert_eq!(consent(t, true, true, true), Consent::Cancelled);
        assert_eq!(consent(t, true, false, true), Consent::Proceed);
        assert_eq!(
            parent_consent(t, true, false, Some(0)).unwrap(),
            Consent::Proceed
        );
        assert!(parent_consent(t, true, false, Some(1)).is_err());
        assert_eq!(
            parent_consent(t, true, true, Some(1)).unwrap(),
            Consent::Cancelled
        );
        assert_eq!(parent_consent(t, true, false, None).unwrap(), Consent::Wait);
        assert_eq!(
            consent(Duration::from_secs(60), true, false, false),
            Consent::ParentStillRunning
        );
        assert_eq!(
            consent(Duration::from_secs(60), false, false, false),
            Consent::ParentStillRunning
        );
        assert_eq!(
            consent(Duration::from_secs(60), false, true, false),
            Consent::Cancelled
        );
        assert!(valid_operation("0123456789abcdef0123456789abcdef"));
        assert!(!valid_operation("0123456789abcdef0123456789abcdeF"));
        assert!(!valid_operation("../folder"));
    }

    #[test]
    fn rollback_and_success_are_observations() {
        use InstallOutcome::*;
        for (code, unchanged, installed, expected) in [
            (0, false, true, Applied),
            (0, true, false, RecoveryRequired),
            (0, true, true, RecoveryRequired),
            (0, false, false, RecoveryRequired),
            (3010, false, false, RebootRequired),
            (1641, true, false, RebootRequired),
            (1618, true, false, Busy),
            (1602, true, false, Cancelled),
            (1603, true, false, FailedRestored),
            (1603, false, false, RecoveryRequired),
            (1602, false, false, RecoveryRequired),
            (1618, false, false, RecoveryRequired),
        ] {
            assert_eq!(classify(code, unchanged, installed), expected);
        }
    }

    #[test]
    fn trust_key_matches_the_legacy_worker() {
        let source =
            include_str!("../../../../Windows/src/CodeRim.Core/Services/InstallerUpdates.cs");
        assert!(source.contains(&format!("public const string PublicKey = \"{PUBLIC_KEY}\"")));
    }
}
