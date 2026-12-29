//! Read only the Windows Installer property tables and template summary.
//! No installer custom action can run during these checks.
use super::*;
use std::ptr::null;
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS, System::ApplicationInstallationAndServicing::*,
};

struct Msi(MSIHANDLE);
impl Drop for Msi {
    fn drop(&mut self) {
        // SAFETY: Only nonzero, successfully opened handles enter Msi.
        unsafe {
            MsiCloseHandle(self.0);
        }
    }
}
fn opened(run: impl FnOnce(*mut MSIHANDLE) -> u32) -> Result<Msi> {
    let mut handle = 0;
    if run(&mut handle) != ERROR_SUCCESS || handle == 0 {
        return Err(Error::Metadata);
    }
    Ok(Msi(handle))
}
fn text(read: impl FnOnce(*mut u16, *mut u32) -> u32) -> Result<String> {
    let mut buffer = [0u16; 512];
    let mut len = buffer.len() as u32;
    if read(buffer.as_mut_ptr(), &mut len) != ERROR_SUCCESS
        || len == 0
        || len as usize >= buffer.len()
    {
        return Err(Error::Metadata);
    }
    String::from_utf16(&buffer[..len as usize]).map_err(|_| Error::Metadata)
}

impl Msi {
    fn scalar(&self, sql: &str) -> Result<String> {
        // SAFETY: Static SELECT statements only. Each handle is owned until
        // the last operation using it, and the text buffer is caller-owned.
        unsafe {
            let view = opened(|out| MsiDatabaseOpenViewW(self.0, wide(sql).as_ptr(), out))?;
            if MsiViewExecute(view.0, 0) != ERROR_SUCCESS {
                return Err(Error::Metadata);
            }
            let row = opened(|out| MsiViewFetch(view.0, out))?;
            let value = text(|ptr, len| MsiRecordGetStringW(row.0, 1, ptr, len))?;
            MsiViewClose(view.0);
            Ok(value)
        }
    }
    fn property(&self, key: &'static str) -> Result<String> {
        self.scalar(&format!(
            "SELECT `Value` FROM `Property` WHERE `Property` = '{key}'"
        ))
    }
    fn template(&self) -> Result<Architecture> {
        // SAFETY: PID_TEMPLATE is a string property. Zero update count and
        // a null path use the open read-only Installer database.
        unsafe {
            let summary = opened(|out| MsiGetSummaryInformationW(self.0, null(), 0, out))?;
            let template = text(|ptr, len| {
                MsiSummaryInfoGetPropertyW(
                    summary.0,
                    7,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    ptr,
                    len,
                )
            })?;
            template
                .split(';')
                .next()
                .ok_or(Error::Metadata)?
                .to_ascii_lowercase()
                .parse()
        }
    }
}

pub(super) fn verify(msi: &Path, expected: &Identity) -> Result<()> {
    // SAFETY: This is a locked, authenticated installer file opened read-only.
    let db =
        opened(|out| unsafe { MsiOpenDatabaseW(wide(msi).as_ptr(), MSIDBOPEN_READONLY, out) })?;
    let root =
        db.scalar("SELECT `DefaultDir` FROM `Directory` WHERE `Directory` = 'INSTALLFOLDER'")?;
    if db
        .scalar("SELECT `Directory_Parent` FROM `Directory` WHERE `Directory` = 'INSTALLFOLDER'")?
        != "ProgramsDirectory"
    {
        return Err(Error::Metadata);
    }
    let database = preview::Database {
        identity: Identity {
            build: db.property("PreviewBuild")?.parse()?,
            architecture: db.template()?,
            product_code: db.property("ProductCode")?,
            inventory_sha256: db.property("PreviewInventory")?,
        },
        name: db.property("ProductName")?,
        version: db.property("ProductVersion")?,
        revision_order: db.property("PreviewRevisionOrder")?,
        upgrade: db.property("UpgradeCode")?,
        root,
        programs: db.scalar(
            "SELECT `DefaultDir` FROM `Directory` WHERE `Directory` = 'ProgramsDirectory'",
        )?,
        parent: db.scalar(
            "SELECT `Directory_Parent` FROM `Directory` WHERE `Directory` = 'ProgramsDirectory'",
        )?,
    };
    database.verify(expected)?;
    // A major upgrade must allocate a new, unregistered ProductCode.
    // SAFETY: The product code is a validated, terminated UTF-16 GUID.
    if unsafe { MsiQueryProductStateW(wide(&expected.product_code).as_ptr()) }
        != INSTALLSTATE_UNKNOWN
    {
        return Err(Error::Recovery);
    }
    Ok(())
}

pub(super) fn registered(expected: &Identity) -> Result<()> {
    let code = wide(&expected.product_code);
    // SAFETY: The GUID and both field names are terminated UTF-16 strings.
    // No repair, activation or installation is requested.
    unsafe {
        if MsiQueryProductStateW(code.as_ptr()) != INSTALLSTATE_DEFAULT
            || text(|ptr, len| {
                MsiGetProductInfoW(
                    code.as_ptr(),
                    INSTALLPROPERTY_INSTALLEDPRODUCTNAME,
                    ptr,
                    len,
                )
            })? != preview::TITLE
            || text(|ptr, len| {
                MsiGetProductInfoW(code.as_ptr(), INSTALLPROPERTY_VERSIONSTRING, ptr, len)
            })? != expected.build.version.to_string()
        {
            return Err(Error::Recovery);
        }
    }
    Ok(())
}
