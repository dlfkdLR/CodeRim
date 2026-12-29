use super::{Architecture, BuildResult, Channel, Inventory, Path, Version, fs};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

fn escape(label: &str) -> String {
    label
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub(super) fn product_code(channel: Channel, architecture: Architecture) -> String {
    let id = format!(
        "{}-{}-{}",
        channel.name(),
        env!("CARGO_PKG_VERSION"),
        architecture.name()
    );
    Uuid::new_v5(
        &Uuid::from_u128(0x23618dd8_5342_49c3_88ea_fd3870208c4f),
        id.as_bytes(),
    )
    .hyphenated()
    .to_string()
    .to_uppercase()
}

fn identifier(prefix: char, relative: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(relative.as_bytes()));
    format!("{prefix}{}", &hash[..24])
}

/// Keep the existing component namespace only for the explicit migration lab.
/// Neither the normal preview nor its shortcuts and aliases share product IDs.
pub(super) fn wix_payload(inventory: &Inventory, channel: Channel) -> BuildResult<String> {
    inventory.validate()?;
    let mut directories: BTreeMap<String, String> = BTreeMap::from([
        ("".into(), "INSTALLFOLDER".into()),
        ("bin".into(), "CliBinDirectory".into()),
    ]);
    let (namespace, registry) = match channel {
        Channel::Preview => (
            0x336ece8c_945c_4cee_a86e_8555a332016b,
            r"Software\CodeRim\RustPreview\Installer\Files",
        ),
        Channel::MigrationLab => (
            0xeb9a7d9d_f86c_48c3_bef3_01f30c131c2c,
            r"Software\CodeRim\Installer\Files",
        ),
    };
    let base = Uuid::from_u128(namespace);
    // Per-file components are architecture-specific for previews. The
    // migration lab must retain the exact legacy path-based identifiers.
    let components = if channel == Channel::Preview {
        Uuid::new_v5(&base, inventory.architecture.name().as_bytes())
    } else {
        base
    };
    let mut entries = String::new();
    let mut declarations = String::new();
    for item in &inventory.files {
        let path = &item.path;
        // Restrict the compiler input to static package names. User strings
        // are never substituted into WiX preprocessor directives.
        if path.contains(['$', '!', '[', ']']) {
            return Err("Unexpected WiX identifier".into());
        }
        let parent = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut at = String::new();
        for segment in parent.split('/').filter(|segment| !segment.is_empty()) {
            let parent_id = directories
                .get(&at)
                .ok_or("Missing parent directory")?
                .clone();
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(segment);
            directories.entry(at.clone()).or_insert_with(|| {
                let id = identifier('D', &at);
                declarations.push_str(&format!(
                    "    <DirectoryRef Id=\"{parent_id}\"><Directory Id=\"{id}\" Name=\"{}\" /></DirectoryRef>\n",
                    escape(segment)));
                id
            });
        }
        let dir = directories
            .get(parent)
            .ok_or("Missing component directory")?;
        let id = identifier('F', path);
        let file_id = if path == "CodeRim.exe" {
            "AppExecutable"
        } else {
            &id
        };
        // ZIP extraction can give unversioned files different creation and
        // modification times. During portable adoption, install these assets
        // with the versioned GUI instead of retaining stale bootstrap hashes.
        // The registry value remains the key path for every component.
        let companion = match (channel, path.as_str()) {
            (_, "CodeRim.exe" | "CodeRim.UpdateWorker.exe" | "CodeRim.install.json") => "",
            (Channel::Preview, _) => r#" CompanionFile="AppExecutable""#,
            (Channel::MigrationLab, _) => "",
        };
        let source = escape(&path.replace('/', "\\"));
        let guid = Uuid::new_v5(&components, path.as_bytes());
        entries.push_str(&format!(r#"      <Component Id="{id}" Directory="{dir}" Guid="{guid}">
        <File Id="{file_id}" Source="$(var.PublishRoot)\{source}"{companion} />
        <RegistryValue Root="HKCU" Key="{registry}" Name="{id}" Value="1" Type="integer" KeyPath="yes" />
"#));
        if dir != "INSTALLFOLDER" && dir != "CliBinDirectory" {
            entries.push_str(&format!(
                "        <RemoveFolder Id=\"R{id}\" On=\"uninstall\" />\n"
            ));
        }
        entries.push_str("      </Component>\n");
    }
    Ok(format!(
        r#"<Wix xmlns="http://wixtoolset.org/schemas/v4/wxs">
  <Fragment>
{declarations}    <ComponentGroup Id="Payload">
{entries}    </ComponentGroup>
  </Fragment>
</Wix>
"#
    ))
}

pub(super) fn store_manifest(
    store: &Path,
    arch: Architecture,
    channel: Channel,
) -> BuildResult<String> {
    let mut template = fs::read_to_string(store.join("AppxManifest.template.xml"))?;
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(store.join("store-identity.json"))?)?;
    let get = |name: &str| {
        identity[name]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .ok_or("Missing store identity")
    };
    let name = match channel {
        Channel::Preview => {
            template = template
                .replace("Alias=\"coderim.exe\"", "Alias=\"coderim-preview.exe\"")
                .replace(
                    "Alias=\"CodeRimCLI.exe\"",
                    "Alias=\"CodeRimRustPreviewCLI.exe\"",
                )
                .replace(
                    "DisplayName=\"CodeRim\"",
                    "DisplayName=\"CodeRim Rust Preview\"",
                )
                .replace(
                    "<DisplayName>CodeRim</DisplayName>",
                    "<DisplayName>CodeRim Rust Preview</DisplayName>",
                );
            "CodeRim.Rust.Preview.LocalTest"
        }
        Channel::MigrationLab => get("IdentityName")?,
    };
    let xml = template
        .replace("$IdentityName$", &escape(name))
        .replace("$Publisher$", &escape(get("Publisher")?))
        .replace(
            "$PublisherDisplayName$",
            &escape(get("PublisherDisplayName")?),
        )
        .replace("$Version$", &format!("{}.0", Version::current()))
        .replace("$Architecture$", arch.name());
    let body = xml
        .split_once("<Package")
        .ok_or("Store manifest lacks a package element")?
        .1;
    if body.contains('$') || body.matches("ExecutionAlias Alias=").count() != 2 {
        return Err("Unexpected Store template tokens or aliases".into());
    }
    Ok(xml)
}

#[cfg(test)]
mod tests {
    use super::*;
    use coderim_update_worker::Entry;

    #[test]
    fn preview_isolation_and_migration_component_ids() {
        let entry = |path: &str| Entry {
            path: path.into(),
            sha256: "1".repeat(64),
            size: 1,
        };
        let inventory = Inventory {
            schema: 1,
            product: "CodeRim".into(),
            version: Version::current().to_string(),
            architecture: Architecture::X64,
            files: vec![
                entry("CodeRim.exe"),
                entry("CodeRim.UpdateWorker.exe"),
                entry("CodeRim.bootstrap.json"),
                entry("CodeRim.install.json"),
                entry("CodeRimCLI.exe"),
                entry("Assets/ProviderLogos/C.svg"),
            ],
        };
        let preview = wix_payload(&inventory, Channel::Preview).unwrap();
        let migration = wix_payload(&inventory, Channel::MigrationLab).unwrap();
        assert!(preview.contains("AppExecutable"));
        let companion = r#" CompanionFile="AppExecutable""#;
        assert_eq!(preview.matches(companion).count(), 3);
        for file in ["CodeRim.bootstrap.json", "CodeRimCLI.exe", "C.svg"] {
            assert!(preview.contains(&format!(r#"\{file}"{companion}"#)));
        }
        assert!(!migration.contains("CompanionFile"));
        assert!(preview.contains(r"Software\CodeRim\RustPreview\Installer\Files"));
        assert!(!preview.contains(r"Software\CodeRim\Installer\Files"));
        let existing = Uuid::new_v5(
            &Uuid::from_u128(0xeb9a7d9d_f86c_48c3_bef3_01f30c131c2c),
            b"CodeRim.exe",
        )
        .to_string();
        assert!(migration.contains(&existing) && !preview.contains(&existing));
        assert_ne!(
            product_code(Channel::Preview, Architecture::X64),
            product_code(Channel::MigrationLab, Architecture::X64)
        );
        assert_ne!(
            product_code(Channel::Preview, Architecture::X64),
            product_code(Channel::Preview, Architecture::Arm64)
        );
        assert_eq!(preview, wix_payload(&inventory, Channel::Preview).unwrap());
        let arm = Inventory {
            architecture: Architecture::Arm64,
            ..inventory.clone()
        };
        let other = wix_payload(&arm, Channel::Preview).unwrap();
        for guid in preview
            .split("Guid=\"")
            .skip(1)
            .map(|item| item.split('"').next().unwrap())
        {
            assert!(!other.contains(guid));
        }
        assert_eq!(migration, wix_payload(&arm, Channel::MigrationLab).unwrap());
    }

    #[test]
    fn store_preview_does_not_take_production_aliases() {
        let store = super::super::repository().join("Windows/Installer/Store");
        let preview = store_manifest(&store, Architecture::Arm64, Channel::Preview).unwrap();
        assert!(preview.contains("Alias=\"coderim-preview.exe\""));
        assert!(!preview.contains("Alias=\"coderim.exe\""));
        assert!(preview.contains("ProcessorArchitecture=\"arm64\""));
        let prior = store_manifest(&store, Architecture::X64, Channel::MigrationLab).unwrap();
        assert!(prior.contains("Alias=\"coderim.exe\""));
    }
}
