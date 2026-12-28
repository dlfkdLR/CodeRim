//! Build-time Windows resource adapter. No environment change for non-Windows targets.
use std::{env, fs, path::PathBuf, process::Command};

fn sdk_rc() -> Option<PathBuf> {
    let root = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Windows Kits/10"))
        })?;
    let host = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let mut compilers: Vec<_> = fs::read_dir(root.join("bin"))
        .ok()?
        .flatten()
        .filter(|d| d.file_name().to_string_lossy().starts_with("10."))
        .map(|d| d.path().join(host).join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    compilers.sort();
    compilers.pop()
}

pub fn embed(binary: &str, original: &str, description: &str) {
    println!("cargo:rerun-if-changed=../../platform/windows/packaging/resources.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let target = env::var("TARGET").unwrap();
    let msvc = target.ends_with("-msvc");
    let key = format!("RC_{}", target.replace('-', "_"));
    println!("cargo:rerun-if-env-changed={key}");
    println!("cargo:rerun-if-env-changed=RC");
    let explicit = env::var_os(key)
        .or_else(|| env::var_os("RC"))
        .map(PathBuf::from);
    // MSVC cross-checks on Unix do not link. Cross-linked release builds
    // use gnullvm and require the matching windres, as documented.
    if msvc && !cfg!(windows) && explicit.is_none() {
        return;
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (file, source) in [
        (
            "CodeRim.ico",
            "../../../Windows/src/CodeRim.Windows/Assets/CodeRim.ico",
        ),
        (
            "CodeRim.manifest",
            "../../platform/windows/packaging/CodeRim.manifest",
        ),
    ] {
        println!("cargo:rerun-if-changed={source}");
        fs::copy(source, output.join(file)).expect("copy CodeRim resources");
    }
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let product = version.split(['-', '+']).next().unwrap();
    let numeric = product.replace('.', ",");
    let flags = if version.contains('-') { 2 } else { 0 };
    let source = format!(
        r#"
1 ICON "CodeRim.ico"
1 24 "CodeRim.manifest"
1 VERSIONINFO
 FILEVERSION {numeric},0
 PRODUCTVERSION {numeric},0
 FILEFLAGSMASK 0x3fL
 FILEFLAGS {flags}
 FILEOS 0x40004L
 FILETYPE 1
 FILESUBTYPE 0
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "CompanyName", "CodeRim\0"
   VALUE "FileDescription", "{description}\0"
   VALUE "FileVersion", "{product}.0\0"
   VALUE "OriginalFilename", "{original}\0"
   VALUE "ProductName", "CodeRim\0"
   VALUE "ProductVersion", "{version}\0"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0409, 1200
 END
END
"#
    );
    fs::write(output.join("CodeRim.rc"), source).expect("write Windows resource script");
    let (compiler, file, args): (_, _, &[&str]) = if msvc {
        (
            explicit.or_else(sdk_rc).unwrap_or_else(|| "rc.exe".into()),
            "CodeRim.res",
            &["/nologo", "/foCodeRim.res", "CodeRim.rc"],
        )
    } else {
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        (
            explicit.unwrap_or_else(|| format!("{arch}-w64-mingw32-windres").into()),
            "CodeRim.o",
            &["-i", "CodeRim.rc", "-O", "coff", "-o", "CodeRim.o"],
        )
    };
    let status = Command::new(&compiler)
        .current_dir(&output)
        .args(args)
        .status()
        .unwrap_or_else(|err| panic!("Windows resource compiler {compiler:?}: {err}"));
    assert!(
        status.success(),
        "Could not embed the CodeRim icon, version and app manifest"
    );
    println!(
        "cargo:rustc-link-arg-bin={binary}={}",
        output.join(file).display()
    );
}
