use super::*;
use crate::Inventory;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    product: String,
    version: String,
    format: String,
    architecture: Architecture,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Bootstrap {
    version: String,
    gui_sha256: String,
    worker_sha256: String,
}

/// The inventory digest is recorded by the MSI and independently covered
/// by the signed preview manifest. A missing alias, modified bridge, moved
/// resource, or unexpected file stops automatic replacement and restart.
pub fn verify_installation(root: &Path, expected: &Identity) -> Result<Inventory> {
    if !valid_product_code(&expected.product_code)
        || !valid_lower_hex(&expected.inventory_sha256, 64)
        || root.join(".coderim-install.json").try_exists()?
    {
        return Err(Error::Recovery);
    }
    let marker: Marker =
        serde_json::from_slice(&bounded(&root.join("CodeRim.install.json"), 4096)?)
            .map_err(|_| Error::Metadata)?;
    let bootstrap: Bootstrap =
        serde_json::from_slice(&bounded(&root.join("CodeRim.bootstrap.json"), 4096)?)
            .map_err(|_| Error::Metadata)?;
    if marker.product != PRODUCT
        || marker.format != "msi"
        || marker.version != expected.build.version.to_string()
        || marker.architecture != expected.architecture
        || bootstrap.version != marker.version
    {
        return Err(Error::Metadata);
    }
    let inventory = Inventory::capture(root, expected.build.version, expected.architecture)?;
    let file = |name: &str| {
        inventory
            .files
            .iter()
            .find(|f| f.path == name)
            .ok_or(Error::Integrity)
    };
    if inventory.checksum()? != expected.inventory_sha256
        || file("CodeRim.exe")?.sha256 != bootstrap.gui_sha256
        || file("CodeRim.UpdateWorker.exe")?.sha256 != bootstrap.worker_sha256
    {
        return Err(Error::Integrity);
    }
    for name in [
        "CodeRimCLI.exe",
        "coderim-claude-bridge.exe",
        "bin/coderim-preview.cmd",
        "Resources/pricing.json",
        "Resources/providers.json",
    ] {
        file(name)?;
    }
    inventory.verify_images(root)?;
    Ok(inventory)
}
