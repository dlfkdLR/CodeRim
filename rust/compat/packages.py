#!/usr/bin/env python3
"""Verify five local CodeRim preview candidates and assemble a new, offline release folder."""
import argparse
import base64
import csv
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as XML
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "rust/apple"))
from mac_channel import channel as mac_channel

MAC_ID = "dev.coderim.CodeRim.RustPreview"
PHONE_ID = MAC_ID + ".Mobile"
CATALOG = "rust/crates/contracts/resources/providers.json"
PRICING = "Windows/src/CodeRim.Core/Resources/pricing.json"
WIN_ASSETS = "Windows/src/CodeRim.Windows/Assets"
STORE = "Windows/Installer/Store"
MAC_ASSETS = "Sources/CodeRim/Resources"
WIN_ARCHES = {"x64": ("x86_64", 0x8664), "arm64": ("aarch64", 0xAA64)}
MAC_ARCHES = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
RELAY_MODULES = {"alarms", "apns", "bridge", "http", "module", "relay", "sql", "store", "worker"}
SITE_FILES = {
    "preview.html", "preview-en.html", "preview-providers.json", "index.html", "app.js",
    "styles.css", "providers.js", "terminal-examples.js", "preview.js", "preview.css",
    "robots.txt", "sitemap.xml", "vercel.json",
}
STATIC_INPUTS = {"website/" + name for name in SITE_FILES} | {
    "Config/RustPreview.env", "rust/Cargo.toml", "rust/Cargo.lock", "rust/rust-toolchain.toml", "rust/dependencies.csv",
    "rust/apps/site/resources/page.html", "website/scripts/test-language.py",
    "rust/dependencies.py", "rust/crates/mobile/README.md", "rust/crates/providers/README.md",
    "Tests/Scripts/rust_validation_tests.py", "Tests/Scripts/companion_cli_tests.py",
    "Scripts/verify_rust.py", "Scripts/validate_docs.py", "website/scripts/sync-providers.py",
    "Windows/tests/cli_regression_tests.py", "Windows/src/CodeRim.Core/Services/UsageRepository.cs",
    "Windows/src/CodeRim.Core/Services/InstallerUpdates.cs", "Sources/CodeRimShared/CompanionProviderID.swift",
    "LICENSE", "NOTICE",
    "Assets/AppIcon.icns", MAC_ASSETS + "/ThirdPartyLicenses/CodexBar.txt",
    WIN_ASSETS + "/CodeRim.ico", "Windows/Scripts/coderim.cmd", PRICING,
    "Windows/src/CodeRim.Core/Resources/providers.json", STORE + "/AppxManifest.template.xml",
    STORE + "/store-identity.json", "iOS/CodeRimMobile/PrivacyInfo.xcprivacy",
}
# Build sources are not limited to git's index, so uncommitted work is covered.
SOURCE_EXT = {".rs", ".toml", ".py", ".swift", ".strings", ".command", ".modulemap", ".h",
              ".sh", ".ps1", ".manifest", ".wxs", ".cs", ".csproj", ".mjs", ".sql", ".xml"}
SOURCE_TREES = ("rust/apps", "rust/crates", "rust/platform", "rust/apple", "rust/compat", "rust/xtask",
                "MobileRelay/test", "MobileRelay/src")
RESOURCE_TREES = ("Assets/GlyphOutlines", "Tests/Fixtures", "website/assets", WIN_ASSETS + "/ProviderLogos", STORE + "/Assets",
                  MAC_ASSETS + "/ProviderLogos", "iOS/CodeRimMobile/Assets.xcassets")
IGNORED_DIRS = {"target", "dist", "__pycache__", "node_modules", "DerivedData", "obj"}


class Invalid(Exception):
    """Only fixed check names may cross the CLI error boundary."""


def require(ok, label):
    if not ok:
        raise Invalid(label)


def command(*args, cwd=None, failure=False):
    task = subprocess.run([str(a) for a in args], capture_output=True, cwd=cwd,
                          env={**os.environ, "LC_ALL": "C", "LANG": "C"}, timeout=120)
    require((task.returncode != 0) == failure, "local tool result")
    return task.stdout, task.stderr


def sha(data):
    return hashlib.sha256(data).hexdigest()


def digest(file):
    require(file.is_file() and not file.is_symlink(), "regular input file")
    result = hashlib.sha256()
    with file.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            result.update(chunk)
    return result.hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=True, separators=(",", ":")).encode("ascii")


def read(file, limit=8 << 20):
    require(file.is_file() and not file.is_symlink() and file.stat().st_size <= limit, "bounded input")
    return file.read_bytes()


def distinct(pairs):
    obj = dict(pairs)
    require(len(pairs) == len(obj), "duplicate JSON key")
    return obj


def load(file):
    return json.loads(read(file), object_pairs_hook=distinct)


def write(file, data):
    file.parent.mkdir(parents=True, exist_ok=True)
    with file.open("xb") as out:
        out.write(data)


def emit(file, item):
    write(file, (json.dumps(item, sort_keys=True, indent=2, ensure_ascii=True) + "\n").encode())


def copy(file, dest, expected):
    dest.parent.mkdir(parents=True, exist_ok=True)
    with file.open("rb") as src, dest.open("xb") as out:
        shutil.copyfileobj(src, out)
    require(digest(dest) == expected, "copied file checksum")


def clean(name):
    require(isinstance(name, str) and name and not any(x in ("", ".", "..") for x in name.split("/"))
            and not re.search(r"[\\:\x00-\x1f\x7f]", name), "relative payload name")
    return name


def source_paths(root):
    paths = set(STATIC_INPUTS)
    for relative in SOURCE_TREES + RESOURCE_TREES:
        tree = root / relative
        require(tree.is_dir() and not tree.is_symlink(), "source tree")
        for d, subdirs, files in os.walk(tree):
            subdirs[:] = [s for s in subdirs if not s.startswith(".") and s not in IGNORED_DIRS]
            for sub in subdirs:
                require(not (Path(d) / sub).is_symlink(), "source directory link")
            for name in files:
                if name.startswith("."):
                    continue
                p = Path(d) / name
                key = clean(p.relative_to(root).as_posix())
                if relative in RESOURCE_TREES:
                    include = p.suffix in {".png", ".svg", ".json", ".pdf", ".webp", ".avif", ".jpg", ".txt"}
                elif p.suffix in {".json", ".jsonl"}:
                    # Input catalogs and deterministic fixtures only. Ignore profiling output.
                    include = any(s in Path(key).parts for s in ("fixtures", "resources", "clients", "test"))
                    include |= relative == "rust/compat" and (
                        name in {"cli.json", "snapshot.json", "usage-today.json"}
                        or key.startswith("rust/compat/baseline/macos/inputs/"))
                else:
                    include = p.suffix in SOURCE_EXT
                if include:
                    paths.add(key)
    return sorted(paths)


def source_snapshot(root):
    commit = command("/usr/bin/git", "rev-parse", "--verify", "HEAD", cwd=root)[0].strip().decode("ascii")
    require(re.fullmatch(r"[a-f0-9]{40,64}", commit), "git HEAD")
    versions = re.findall(r'^version\s*=\s*"(\d+\.\d+\.\d+-rust\.\d+)"\s*$',
                          read(root / "rust/Cargo.toml").decode(), re.M)
    require(len(versions) == 1, "workspace preview version")
    files = {name: digest(root / name) for name in source_paths(root)}
    require(CATALOG in files and "rust/apps/desktop/src/main.rs" in files, "source coverage")
    record = {"format": 1, "gitHead": commit, "version": versions[0], "inputs": files}
    return {**record, "sourceDigest": sha(canonical(record))}


def match_source(file, current):
    require(canonical(load(file)) == canonical(current), "source snapshot mismatch")


def check_sums(directory, expected):
    records = {}
    for line in read(directory / "SHA256SUMS", 65536).decode().splitlines():
        match = re.fullmatch(r"([a-f0-9]{64})  (.+)", line)
        require(match and match[2] in expected and match[2] not in records, "checksum inventory")
        records[match[2]] = match[1]
    require(set(records) == expected, "checksum coverage")
    for name, value in records.items():
        require(digest(directory / clean(name)) == value, "candidate checksum")
    return records


def sidecar(file):
    value = digest(file)
    require(read(file.with_name(file.name + ".sha256"), 4096).decode("utf-8-sig").splitlines()
            == [f"{value}  {file.name}"], "Windows checksum")
    return value


def tree(root, mac=False):
    """Map only regular files and allowed Sparkle links to their content, size and execution bit."""
    require(root.is_dir() and not root.is_symlink(), "payload directory")
    data = {}
    for path in sorted(root.rglob("*")):
        key = clean(path.relative_to(root).as_posix())
        if path.is_symlink():
            require(mac and key.startswith("Contents/Frameworks/Sparkle.framework/")
                    and path.resolve(strict=True).is_relative_to(root.resolve()), "unexpected bundle link")
            target = os.readlink(path)
            require(not os.path.isabs(target), "absolute framework link")
            target = target.encode()
            data[key] = {"link": True, "size": len(target), "sha256": sha(target)}
        elif not path.is_dir():
            data[key] = {"size": path.stat().st_size, "sha256": digest(path),
                         "executable": bool(path.stat().st_mode & 0o111)}
    require(data and len({n.casefold() for n in data}) == len(data), "empty or colliding payload")
    return data


def hashes(items):
    return {name: f["sha256"] for name, f in items.items()}


def verify_zip(file, expected, prefix="", modes=False, msix=False):
    prefix = prefix + "/" if prefix else ""
    names = {prefix + name: detail for name, detail in expected.items()}
    allowed_dirs = {str(p) for name in names for p in Path(name).parents if str(p) != "."}
    extra = {"AppxBlockMap.xml", "[Content_Types].xml"} if msix else set()
    seen = set()
    with zipfile.ZipFile(file) as archive:
        for info in archive.infolist():
            name = clean(info.filename.removesuffix("/"))
            require(info.orig_filename == info.filename and name not in seen
                    and not info.flag_bits & 1, "ambiguous ZIP member")
            seen.add(name)
            mode = info.external_attr >> 16
            if info.is_dir():
                require(name in allowed_dirs and not stat.S_ISLNK(mode) and not info.file_size, "ZIP directory")
                continue
            if name in extra:
                require(info.file_size < 2 << 20 and not stat.S_ISLNK(mode), "MSIX metadata size")
                continue
            require(name in names, "unexpected ZIP file")
            item = names[name]
            linked = item.get("link", False)
            require(info.file_size == item["size"] and stat.S_ISLNK(mode) == linked
                    and (linked or stat.S_IFMT(mode) in (0, stat.S_IFREG)), "ZIP type or size")
            if modes and not linked:
                require(bool(mode & 0o111) == item["executable"], "ZIP executable permission")
            require(sha(archive.read(info)) == item["sha256"], "ZIP content")
        require(seen - allowed_dirs == set(names) | extra, "missing ZIP file")
        return block_map(archive, expected) if msix else None


def make_zip(root, records, dest, prefix=""):
    dest.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(dest, mode="x", compression=zipfile.ZIP_DEFLATED) as out:
        for name, item in sorted(records.items()):
            require(not item.get("link"), "new archive link")
            member = zipfile.ZipInfo((prefix + "/" if prefix else "") + name)
            member.create_system = 3
            member.external_attr = (stat.S_IFREG | (0o755 if item["executable"] else 0o644)) << 16
            out.writestr(member, read(root / name, 128 << 20), compress_type=zipfile.ZIP_DEFLATED)
    verify_zip(dest, records, prefix, modes=True)


def license_count(product, path, rows):
    catalog = {(r["crate"], r["version"]): r for r in
               csv.DictReader(read(ROOT / "rust/dependencies.csv").decode().splitlines())}
    names = set()
    for name, version, license_id in rows:
        pair = (name, version)
        require(pair not in names and pair in catalog and catalog[pair]["SPDX"] == license_id,
                "license inventory mismatch")
        names.add(pair)
        if product == "macOS":
            notices = list((path / (name + "-" + version)).glob("NOTICE-*.txt"))
            require(notices and all(read(f).strip() for f in notices), "missing Mac license text")
    core = {"serde", "serde_json", "sha2"}
    if product in {"Windows", "macOS"}:
        core |= {"rusqlite", "reqwest"}
    require({n for n, _ in names} >= core, "missing dependency notices")
    return len(names)


def text_notices(file, product, header):
    body = read(file, 32 << 20).decode()
    require(body.startswith(header + "\n"), "notice target")
    parts = re.split(r"^([A-Za-z0-9_-]+) (\d+\.\S+) · (.+)$", body, flags=re.M)
    rows = []
    for i in range(1, len(parts), 4):
        name, version, spdx, detail = parts[i:i + 4]
        text = detail.strip().split("\n", 1)
        require(len(text) == 2 and text[0].startswith("https://") and text[1].strip(), "missing license text")
        rows.append((name, version, spdx))
    return license_count(product, None, rows)


def apple_version(version):
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-rust\.[0-9]+", version), "Apple preview version")
    marketing, revision = version.split("-rust.")
    major, minor, patch = map(int, marketing.split("."))
    return marketing, f"{major * 10000 + minor * 100 + patch}.{revision}"


def apple_info(path, version, identifier, executable, extension=False, ios=False):
    fields = plistlib.loads(read(path / "Info.plist"))
    marketing, build = apple_version(version)
    require(fields["CFBundleIdentifier"] == identifier and fields["CFBundleExecutable"] == executable
            and fields["CFBundleShortVersionString"] == marketing and fields["CFBundleVersion"] == build
            and fields["CFBundlePackageType"] == ("XPC!" if extension else "APPL"), "Apple identity or version")
    if extension:
        require(fields["NSExtension"]["NSExtensionPointIdentifier"] == "com.apple.widgetkit-extension",
                "Apple extension kind")
    if ios:
        require(fields["DTPlatformName"] == "iphoneos" and fields["NSSupportsLiveActivities"] is True,
                "iOS device platform")
    return fields


def mac_record(file, source, evidence=None):
    report = load(file)
    inputs = report["inputs"]
    required = {"rust/Cargo.toml", "rust/Cargo.lock", "rust/rust-toolchain.toml",
                "Config/RustPreview.env", "rust/apple/mac_channel.py", "rust/apple/mac_appcast.py",
                "rust/apple/macos.py", "rust/apple/mac_distribution.py",
                "rust/platform/macos/src/lib.rs", "rust/platform/apple-bridge/src/lib.rs",
                "rust/crates/runtime/src/lib.rs", "rust/apps/desktop/src/main.rs", CATALOG,
                "rust/apps/claude-bridge/src/main.rs", "rust/apps/cli/src/main.rs"}
    require(report["version"] == source["version"] and report["baseCommit"] == source["gitHead"]
            and report["build"] == apple_version(source["version"])[1]
            and report["architectures"] == MAC_ARCHES and report["identifier"] == MAC_ID
            and report["codeSigning"] == "ad hoc" and report["notarized"] is False
            and report["sparkleFeedConfigured"] is True, "Mac build provenance")
    require(required <= inputs.keys() and inputs.items() <= source["inputs"].items()
            and report["inputDigest"] == sha(json.dumps(inputs, sort_keys=True).encode()),
            "Mac input hashes")
    # Keep tool versions only. Never copy arbitrary fields from producer metadata.
    xcode, build = report["xcode"]
    require(re.fullmatch(r"Xcode [\d.]+", xcode) and re.fullmatch(r"Build version [A-Za-z0-9]+", build)
            and re.fullmatch(r"rustc [\d.]+ \([a-f0-9]+ [0-9-]+\)", report["rustc"]), "Mac toolchain")
    if evidence:
        keys = ("version", "build", "identifier", "architectures", "codeSigning", "notarized",
                "sparkleFeedConfigured", "baseCommit", "inputDigest", "inputs", "xcode", "rustc")
        emit(evidence, {key: report[key] for key in keys})
    return {"architectures": MAC_ARCHES, "appID": MAC_ID, "build": report["build"],
            "inputDigest": report["inputDigest"], "inputCount": len(inputs),
            "rustc": report["rustc"], "xcode": report["xcode"]}


def mac_signing(app):
    command("/usr/bin/codesign", "--verify", "--deep", "--strict", "--all-architectures", app)
    for name in ("MacOS/coderim-desktop", "Helpers/coderim-preview", "Helpers/coderim-claude-bridge",
                 "PlugIns/CodeRimWidget.appex/Contents/MacOS/CodeRimWidget",
                 "Frameworks/libCodeRimHostServices.dylib"):
        binary = app / "Contents" / name
        require(binary.is_file() and not binary.is_symlink() and binary.stat().st_mode & 0o111,
                "Mac executable")
        archs = command("/usr/bin/lipo", "-archs", binary)[0].split()
        require(sorted(archs) == [b"arm64", b"x86_64"], "Mac universal binary")
        for arch in ("arm64", "x86_64"):
            details = command("/usr/bin/codesign", "-dvv", "--arch", arch, binary)[1].splitlines()
            require(b"Signature=adhoc" in details, "Mac ad-hoc signature")


def mac_resources(app, source):
    inputs = source["inputs"]
    resources = app / "Contents/Resources"
    expected = {"NOTICE.txt": "NOTICE", "providers.json": CATALOG, "pricing.json": PRICING, "LICENSE": "LICENSE",
                "AppIcon.icns": "Assets/AppIcon.icns",
                "ThirdPartyLicenses/CodexBar.txt": MAC_ASSETS + "/ThirdPartyLicenses/CodexBar.txt"}
    for name in ("LaunchClaude.command", "LaunchCodex.command"):
        expected[name] = "rust/apple/Mac/" + name
        require((resources / name).stat().st_mode & 0o111, "Mac terminal helper permissions")
    logos = {row["logo"] for row in load(ROOT / CATALOG)}
    for name in logos:
        require(Path(name).name == name and name.endswith(".svg"), "catalog logo")
        icon = "ProviderLogos/" + name
        original = MAC_ASSETS + "/" + icon
        expected[icon] = original if original in inputs else WIN_ASSETS + "/" + icon
    for name, repo_path in expected.items():
        require(digest(resources / name) == inputs[repo_path], "Mac bundled resource")
    require(set(tree(resources / "ProviderLogos")) == logos, "Mac logo coverage")
    notices = resources / "ThirdPartyLicenses"
    require(read(notices / "Sparkle.txt").strip(), "Sparkle notice")
    pinned = re.search(rb'^FRAMEWORK_SHA = "([a-f0-9]{64})"', read(ROOT / "rust/apple/mac_resources.py"), re.M)
    sparkle = app / "Contents/Frameworks/Sparkle.framework/Versions/B/Sparkle"
    require(pinned and digest(sparkle) == pinned[1].decode(), "Sparkle framework checksum")
    rows = [(r["name"], r["version"], r["license"]) for r in load(notices / "crates.json")]
    return {"logos": len(logos), "dependencies": license_count("macOS", notices, rows)}


def verify_dmg(file, expected):
    command("/usr/bin/hdiutil", "verify", "-quiet", file)
    with tempfile.TemporaryDirectory(prefix="coderim-verify-") as directory:
        mount = Path(directory).resolve() / "volume"
        mount.mkdir()
        result = command("/usr/bin/hdiutil", "attach", "-nobrowse", "-noautoopen", "-readonly",
                         "-mountpoint", mount, "-plist", file)[0]
        try:
            require(any(e.get("mount-point") == str(mount) for e in plistlib.loads(result)["system-entities"]),
                    "private DMG mount point")
            require(os.readlink(mount / "Applications") == "/Applications", "DMG Applications link")
            require(tree(mount / "CodeRim Preview.app", mac=True) == expected, "DMG app differs from ZIP")
        finally:
            command("/usr/bin/hdiutil", "detach", "-quiet", mount)


def local_cask(data, original, final, version, checksum):
    template = f'''cask "coderim-preview" do
  version "{version}"
  sha256 "{checksum}"

  url "{original.as_uri()}"
  name "CodeRim Preview"
  desc "Local usage and limits in the menu bar"
  homepage "https://github.com/dlfkdLR/CodeRim"

  auto_updates true
  depends_on macos: :sonoma

  app "CodeRim Preview.app"
  binary "#{{appdir}}/CodeRim Preview.app/Contents/Helpers/coderim-preview"
end
'''
    require(data == template.encode(), "Mac local Cask")
    return template.replace(original.as_uri(), final.as_uri()).encode()


def mac_package(work, dest, final, source):
    version = source["version"]
    stem = f"CodeRim-Preview-{version}-macOS-universal"
    archive, image, cask = stem + ".zip", stem + ".dmg", "coderim-preview.rb"
    sums = check_sums(work, {archive, image, cask, "macos-build.json"})
    record = mac_record(work / "macos-build.json", source, dest / "evidence/macOS/macos-build.json")
    app = work / "CodeRim Preview.app"
    entries = tree(app, mac=True)
    info = apple_info(app / "Contents", version, MAC_ID, "coderim-desktop")
    settings = {k: v for k, v in info.items() if k.startswith("SU")}
    require(info["CodeRimPreviewVersion"] == version
            and plistlib.dumps(settings) == plistlib.dumps(mac_channel()), "Mac update settings")
    apple_info(app / "Contents/PlugIns/CodeRimWidget.appex/Contents",
               version, MAC_ID + ".widget", "CodeRimWidget", extension=True)
    mac_signing(app)
    record.update(mac_resources(app, source))
    verify_zip(work / archive, entries, app.name, modes=True)
    verify_dmg(work / image, entries)
    for name in (archive, image):
        copy(work / name, dest / "macOS" / name, sums[name])
    write(dest / "macOS" / cask, local_cask(read(work / cask), work / image,
                                           final / "macOS" / image, version, sums[image]))
    return {**record, "builder": "rust/apple/macos.py", "inputChecksums": sums,
            "buildRecord": "evidence/macOS/macos-build.json",
            "appTreeDigest": sha(canonical(entries)), "signature": "ad-hoc",
            "notarized": False, "automaticUpdates": settings["SUAutomaticallyUpdate"],
            "limitations": ["Local Cask is tied to this folder.", "No Developer ID or notarization."]}


WINDOWS_BINS = {"CodeRim.exe", "CodeRim.UpdateWorker.exe", "CodeRimCLI.exe", "coderim-claude-bridge.exe"}
WINDOWS_ALIAS = "bin/coderim-preview.cmd"
WINDOWS_BOOTSTRAP = "CodeRim.bootstrap.json"


def check_pe(data, arch, name, version):
    """Check native PE32+ product identity without loading any Windows code."""
    require(len(data) >= 64 and data[:2] == b"MZ", "Windows executable header")
    pe = struct.unpack_from("<I", data, 60)[0]
    require(pe + 256 <= len(data) and data[pe:pe+4] == b"PE\0\0", "native PE signature")
    header = data[pe:pe + 256]
    require(struct.unpack_from("<H", header, 4)[0] == WIN_ARCHES[arch][1]
            and struct.unpack_from("<H", header, 24)[0] == 0x20B
            and struct.unpack_from("<H", header, 92)[0] == (2 if name == "CodeRim.exe" else 3),
            "Windows architecture or subsystem")
    # Security and CLR data directories must both be empty for these unsigned native candidates.
    require(header[168:176] == header[248:256] == bytes(8), "signed or CLR Windows payload")
    if name in {"CodeRim.exe", "CodeRim.UpdateWorker.exe"}:
        major, minor, patch = map(int, version.split("."))
        fixed = struct.pack("<IIIIII", 0xFEEF04BD, 0x10000, major << 16 | minor, patch << 16,
                            major << 16 | minor, patch << 16)
        require(header[156:160] != bytes(4) and b"PerMonitorV2" in data and fixed in data,
                "Windows native version resource")


def inventory(work, kind, arch, version):
    declared = load(work / (kind + ".inventory.json"))
    entries = tree(work / kind)
    rows = [{"path": name, "size": item["size"], "sha256": item["sha256"]}
            for name, item in entries.items()]
    expected = {"schema": 1, "product": "CodeRim", "architecture": arch, "version": version, "files": rows}
    declared["files"].sort(key=lambda row: row["path"])
    require(canonical(declared) == canonical(expected), "Windows inventory or payload")
    return entries


def block_map(archive, expected):
    types = XML.fromstring(archive.read("[Content_Types].xml"))
    require(types.tag == "{http://schemas.openxmlformats.org/package/2006/content-types}Types"
            and any(t.get("ContentType") == "application/vnd.ms-appx.manifest+xml"
                    and (t.get("PartName") == "/AppxManifest.xml" or t.get("Extension") == "xml") for t in types)
            and any(t.get("ContentType") == "application/vnd.ms-appx.blockmap+xml"
                    and t.get("PartName") == "/AppxBlockMap.xml" for t in types), "MSIX content types")
    doc = XML.fromstring(archive.read("AppxBlockMap.xml"))
    ns = "{http://schemas.microsoft.com/appx/2010/blockmap}"
    require(doc.tag == ns + "BlockMap" and doc.get("HashMethod") == "http://www.w3.org/2001/04/xmlenc#sha256",
            "MSIX SHA-256 block map")
    seen, count = set(), 0
    for item in doc:
        name = clean(item.attrib["Name"].replace("\\", "/"))
        require(item.tag == ns + "File" and name in expected and name not in seen
                and int(item.attrib["Size"]) == expected[name]["size"], "MSIX block map entry")
        seen.add(name)
        with archive.open(name) as body:
            for block in item:
                raw = body.read(65536)
                require(raw and block.tag == ns + "Block"
                        and base64.b64encode(hashlib.sha256(raw).digest()).decode() == block.attrib["Hash"],
                        "MSIX block digest")
                count += 1
            require(not body.read(1), "MSIX unverified block")
    require(seen == set(expected), "MSIX block map coverage")
    return count


def msix_manifest(file, arch, version):
    doc = XML.fromstring(read(file, 65536))
    ns = "{http://schemas.microsoft.com/appx/manifest/foundation/windows10}"
    identity = doc.findall(ns + "Identity")
    require(doc.tag == ns + "Package" and len(identity) == 1 and identity[0].attrib == {
        "Name": "CodeRim.Rust.Preview.LocalTest", "Publisher": "CN=CodeRim Local Test",
        "Version": version + ".0", "ProcessorArchitecture": arch}, "MSIX preview identity")
    apps = doc.findall(f"{ns}Applications/{ns}Application")
    require(sorted(a.get("Executable") for a in apps) == ["CodeRim.exe", "CodeRimCLI.exe"]
            and sorted(a.get("Alias") for a in doc.findall(".//{*}ExecutionAlias"))
            == ["CodeRimRustPreviewCLI.exe", "coderim-preview.exe"], "MSIX executables or aliases")
    gui = next(a for a in apps if a.get("Executable") == "CodeRim.exe")
    desktop = "{http://schemas.microsoft.com/appx/manifest/desktop/windows10/6}"
    restricted = "{http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities}"
    policy = doc.findall(f"{ns}Properties/{desktop}RegistryWriteVirtualization")
    capabilities = doc.findall(f"{ns}Capabilities/{restricted}Capability")
    require(gui.get("Id") == "CodeRim" and gui.get("EntryPoint") == "Windows.FullTrustApplication"
            and len(policy) == 1 and policy[0].text == "disabled"
            and {"runFullTrust", "unvirtualizedResources"} <= {c.get("Name") for c in capabilities},
            "MSIX desktop login identity or registry policy")


def windows_payload(work, arch, version, source):
    build = load(work / "build.json")
    numeric = version.split("-")[0]
    target = build["target"]
    stem = f"CodeRim-Rust-Windows-{version}-{arch}-preview"
    require(build["architecture"] == arch and build["version"] == numeric and build["build"] == version
            and target in {WIN_ARCHES[arch][0] + "-pc-windows-" + abi for abi in ("gnullvm", "msvc")}
            and build["channel"] == "preview" and build["publisherVerified"] is False
            and build["packageStem"] == stem, "Windows build or channel")
    portable = inventory(work, "portable", arch, numeric)
    msix = inventory(work, "msix", arch, numeric)
    files, store = hashes(portable), hashes(msix)
    static = {"Assets/CodeRim.ico": WIN_ASSETS + "/CodeRim.ico", "LICENSE": "LICENSE", "NOTICE": "NOTICE",
              "Resources/pricing.json": PRICING, WINDOWS_ALIAS: "Windows/Scripts/coderim.cmd",
              "Resources/providers.json": "Windows/src/CodeRim.Core/Resources/providers.json"}
    logos, images = {}, {}
    for name, checksum in source["inputs"].items():
        if name.startswith(WIN_ASSETS + "/ProviderLogos/") and name.endswith((".svg", ".png")):
            logos["Assets/ProviderLogos/" + Path(name).name] = checksum
        if name.startswith(STORE + "/Assets/") and name.endswith(".png"):
            images["Assets/" + Path(name).name] = checksum
    resources = {name: source["inputs"][key] for name, key in static.items()}
    resources.update(logos)
    require(logos and images and resources.items() <= files.items()
            and set(files) == WINDOWS_BINS | set(resources) | {WINDOWS_BOOTSTRAP, "THIRD-PARTY-NOTICES.txt"},
            "Windows portable resources or unexpected runtime")
    for name in WINDOWS_BINS:
        check_pe(read(work / "portable" / name, 128 << 20), arch, name, numeric)
    bootstrap = {"guiSha256": files["CodeRim.exe"], "workerSha256": files["CodeRim.UpdateWorker.exe"],
                 "version": numeric}
    require(load(work / "portable" / WINDOWS_BOOTSTRAP) == bootstrap and bootstrap.items() <= build.items(),
            "Windows GUI and update worker pairing")
    deps = text_notices(work / "portable/THIRD-PARTY-NOTICES.txt", "Windows", "CodeRim Rust · Windows · " + target)
    shared = {k: v for k, v in files.items() if k not in {WINDOWS_ALIAS, WINDOWS_BOOTSTRAP, "CodeRim.UpdateWorker.exe"}}
    require(store == {**shared, **images, "AppxManifest.xml": store["AppxManifest.xml"]},
            "MSIX or portable payload mismatch")
    msix_manifest(work / "msix/AppxManifest.xml", arch, numeric)
    # The candidate builder normally emits an MSI staging tree as well.
    # Validate it when present without describing that layout as an installer.
    if (work / "msi").exists() or (work / "msi.inventory.json").exists():
        stage = hashes(inventory(work, "msi", arch, numeric))
        require(files.items() <= stage.items() and stage.keys() - files.keys() == {"CodeRim.install.json"}
                and load(work / "msi/CodeRim.install.json") == {
                    "product": "CodeRim.Windows.RustPreview", "version": numeric,
                    "architecture": arch, "format": "msi"}, "Windows MSI staging consistency")
    details = {"architecture": arch, "target": target, "version": numeric, "build": version,
               "dependencies": deps, "logos": len(logos), "storeImages": len(images),
               "binarySHA256": {k: files[k] for k in sorted(WINDOWS_BINS)},
               "buildRecordSHA256": digest(work / "build.json")}
    return stem, portable, msix, details


def windows_package(root, dest, source):
    results = {}
    for arch in WIN_ARCHES:
        work = root / arch
        stem, portable, msix, record = windows_payload(work, arch, source["version"], source)
        archive = work / (stem + ".zip")
        package = work / "msix-sdk" / (stem + ".msix")
        zip_hash, msix_hash = sidecar(archive), sidecar(package)
        verify_zip(archive, portable)
        blocks = verify_zip(package, msix, msix=True)
        sdk = load(package.parent / "sdk.json")
        require(sdk["architecture"] == arch and sdk["publisherVerified"] is False and sdk["installed"] is False
                and sdk["files"] == len(msix) and sdk["blocks"] == blocks and sdk["archiveSha256"] == msix_hash
                and sdk["guiSha256"] == portable["CodeRim.exe"]["sha256"]
                and re.fullmatch(r"[0-9a-f]{64}", sdk["packerSha256"]), "MSIX SDK evidence")
        for file, checksum in [(archive, zip_hash), (package, msix_hash)]:
            copy(file, dest / "windows" / arch / file.name, checksum)
        for kind in ("portable", "msix"):
            file = work / (kind + ".inventory.json")
            copy(file, dest / "evidence/windows" / arch / file.name, digest(file))
        results[arch] = {**record, "portableFiles": len(portable), "msixFiles": len(msix),
                         "msixBlocks": blocks, "sdkRecordSHA256": digest(package.parent / "sdk.json"),
                         "msixPackerSHA256": sdk["packerSha256"]}
    return {"builder": "rust/apps/update-worker/src/package.rs",
            "msixBuilder": "rust/platform/windows/packaging/cross-msix.ps1", "architectures": results,
            "signature": "unsigned", "installed": False, "publisherVerified": False,
            "limitations": ["No MSI is included.", "No Windows launch, installation or Store approval asserted."]}


def validate_summary(summary, tests, expected):
    counts = ("totalTestCount", "passedTests", "failedTests", "skippedTests", "expectedFailures")
    require(expected and summary.get("result") == "Passed" and all(type(summary.get(k)) is int for k in counts)
            and summary["totalTestCount"] == summary["passedTests"] == len(expected)
            and summary["failedTests"] == summary["skippedTests"] == summary["expectedFailures"] == 0,
            "incomplete iOS test run")

    def cases(nodes):
        for node in nodes:
            if node.get("nodeType") == "Test Case":
                require(node["result"] == "Passed", "iOS test case outcome")
                yield node["name"].removesuffix("()")
            yield from cases(node.get("children", []))

    require(sorted(cases(tests["testNodes"])) == sorted(expected), "iOS test discovery")
    return {k: summary[k] for k in counts}


def ios_tests(work):
    groups = {"PhoneTests": "PhoneUnitTests.swift", "PhoneUITests": "PhoneUITests.swift"}
    require({p.name for p in work.glob("*.xcresult")} == {k + ".xcresult" for k in groups},
            "iOS result bundle selection")
    totals = {}
    for group, source in groups.items():
        file = work / (group + ".xcresult")
        require(file.is_dir() and not file.is_symlink(), "iOS result bundle")
        methods = re.findall(r"^\s*func (test\w+)\(", read(ROOT / "rust/apple/Tests" / source).decode(), re.M)
        data = [json.loads(command("/usr/bin/xcrun", "xcresulttool", "get", "test-results", arg, "--path", file)[0])
                for arg in ("summary", "tests")]
        totals[group] = validate_summary(*data, methods)
    return totals


def ios_device(work, source):
    app = work / "device/DerivedData/Build/Products/Release-iphoneos/CodeRimPhone.app"
    entries = tree(app)
    required = {"CodeRimPhone", "Info.plist", "Assets.car", "ThirdPartyLicenses.json", "PrivacyInfo.xcprivacy",
                "ko.lproj/Localizable.strings", "ko.lproj/InfoPlist.strings",
                "PlugIns/CodeRimLive.appex/CodeRimLive", "PlugIns/CodeRimLive.appex/Info.plist",
                "PlugIns/CodeRimLive.appex/ko.lproj/Localizable.strings"}
    allowed = {"AppIcon60x60@2x.png", "AppIcon76x76@2x~ipad.png", "PkgInfo"}
    for prefix in ("", "PlugIns/CodeRimLive.appex/"):
        allowed.update({prefix + "Metadata.appintents/" + name for name in ("extract.actionsdata", "version.json")})
    require(required <= entries.keys() <= required | allowed, "iOS Release app content")
    extension = app / "PlugIns/CodeRimLive.appex"
    for bundle, identifier, program in [(app, PHONE_ID, "CodeRimPhone"), (extension, PHONE_ID + ".live", "CodeRimLive")]:
        info = apple_info(bundle, source["version"], identifier, program, extension=bundle == extension, ios=True)
        require(info["CFBundleSupportedPlatforms"] == ["iPhoneOS"] and info["MinimumOSVersion"] == "17.2",
                "iOS deployment target")
        binary = bundle / program
        require(binary.stat().st_mode & 0o111 and command("/usr/bin/lipo", "-archs", binary)[0].strip() == b"arm64",
                "iOS device executable")
        layout = command("/usr/bin/otool", "-l", binary)[0]
        require(b"LC_CODE_SIGNATURE" not in layout and re.search(rb"^\s*platform\s+(?:2|IOS)\s*$", layout, re.M),
                "unsigned device Mach-O")
        stderr = command("/usr/bin/codesign", "-d", bundle, failure=True)[1]
        require(b"not signed at all" in stderr, "iOS unsigned bundle")
    require(plistlib.loads(read(app / "PrivacyInfo.xcprivacy")) ==
            plistlib.loads(read(ROOT / "iOS/CodeRimMobile/PrivacyInfo.xcprivacy")), "iOS privacy declaration")
    notices = load(app / "ThirdPartyLicenses.json")
    require(notices == load(work / "ThirdPartyLicenses.json")
            and notices["codeRim"] == read(ROOT / "LICENSE").decode(), "iOS project license")
    rows = []
    for pkg in notices["dependencies"]:
        require(pkg["notices"] and all(text.strip() for text in pkg["notices"].values()), "iOS license text")
        rows.append((pkg["name"], pkg["version"], pkg["license"]))
    count = license_count("iOS", None, rows)
    return app, entries, count


def ios_package(work, dest, source):
    totals = ios_tests(work)
    app, records, dependencies = ios_device(work, source)
    archive = dest / "iOS" / f"CodeRim-Preview-{source['version']}-iOS-arm64-unsigned.zip"
    make_zip(app, records, archive, app.name)
    return {"builder": "rust/apple/ios.py", "appID": PHONE_ID, "target": "aarch64-apple-ios",
            "configuration": "Release-iphoneos", "build": apple_version(source["version"])[1],
            "appTreeDigest": sha(canonical(records)), "signature": "unsigned",
            "simulatorTests": totals, "dependencies": dependencies,
            "limitations": ["Device app archive only. Signing and provisioning are required for installation.",
                            "Test results are for the simulator. No device or App Store verification asserted."]}


def relay_package(work, dest, source):
    modules = {"src/" + name + ".mjs" for name in RELAY_MODULES}
    payload = modules | {"src/relay.wasm", "wrangler.toml", "THIRD-PARTY-NOTICES.txt"}
    records = tree(work)
    require(len(payload) == 12 and set(records) == payload | {"SHA256SUMS"}, "relay file selection")
    sums = check_sums(work, payload)
    require(sums["wrangler.toml"] == source["inputs"]["rust/apps/relay/wrangler.toml"]
            and all(sums[name] == source["inputs"]["rust/apps/relay/worker/" + Path(name).name]
                    for name in modules), "relay adapter mismatch")
    config = read(work / "wrangler.toml").decode()
    for key, expected in {"APPLE_BUNDLE_ID": PHONE_ID, "APNS_ENVIRONMENT": "sandbox", "main": "src/worker.mjs",
                          "name": "coderim-relay-rust-preview"}.items():
        section = config.partition("\n[")[0] if key in {"main", "name"} else config.partition("[vars]")[2]
        require(re.findall(r"^\s*" + key + r"\s*=\s*(.+)$", section, re.M) == ['"' + expected + '"'],
                "relay preview configuration")
    wasm = read(work / "src/relay.wasm")
    require(len(wasm) > 8 and wasm.startswith(b"\0asm\x01\0\0\0"), "WebAssembly module")
    count = text_notices(work / "THIRD-PARTY-NOTICES.txt", "Relay", "CodeRim Rust Preview · Relay")
    make_zip(work, records, dest / "relay" / f"CodeRim-Preview-{source['version']}-relay-wasm.zip")
    return {"builder": "rust/apps/relay/verify.py", "target": "wasm32-unknown-unknown",
            "checksumsVerified": len(sums), "wasmSHA256": sums["src/relay.wasm"], "dependencies": count,
            "apnsEnvironment": "sandbox", "appleBundleID": PHONE_ID, "deployed": False,
            "limitations": ["Local bundle only. No credentials, deployment or push delivery test included."]}


def site_package(work, dest, source):
    records = tree(work)
    expected = {name.removeprefix("website/"): value for name, value in source["inputs"].items()
                if name.startswith("website/assets/") or name.removeprefix("website/") in SITE_FILES}
    require(set(records) == set(expected) | {"preview-search.wasm"}, "website file selection")
    for name, checksum in expected.items():
        if name in {"preview.html", "preview-en.html"}:
            raw = read(work / name)
            hook = b'<body class="preview" data-matcher="preview-search.wasm">'
            require(raw.count(hook) == 1 and raw.count(b'<li data-paid=') == 70 and
                    raw.count(b'<li data-paid="1"') == 3 and raw.count(b'<dd>') == 3,
                    "static website catalog")
            require(sha(raw.replace(hook, b'<body class="preview">')) == checksum, "website HTML drift")
        else:
            require(records[name]["sha256"] == checksum, "website asset drift")
    data = load(work / "preview-providers.json")
    require(data["version"] == source["version"] and len({p["id"] for p in data["providers"]}) == 70,
            "website version and providers")
    require(read(work / "preview-search.wasm").startswith(b"\0asm\x01\0\0\0"), "site Wasm header")
    command("node", "-e", """
        const moduleBytes = require('fs').readFileSync(process.argv[1]);
        const wasm = new WebAssembly.Module(moduleBytes);
        if (WebAssembly.Module.imports(wasm).length) process.exit(1);
        const m = new WebAssembly.Instance(wasm).exports;
        const data = JSON.parse(require('fs').readFileSync(process.argv[2], 'utf8'));
        for (const [term, paid, expected] of [['',0,70],['',1,3],['OpEnCode',0,2],['gemini',0,2],['bedrock',1,1]]) {
          m.coderim_query(paid);
          for (const c of term) m.coderim_key(c.codePointAt(0));
          const matches = data.providers.filter(p => {
            for(const c of p.name + ' ' + p.id) m.coderim_value(c.codePointAt(0));
            return m.coderim_matches(Number(p.paid));
          });
          if (matches.length !== expected) process.exit(2);
        }
    """, work / "preview-search.wasm", work / "preview-providers.json")
    make_zip(work, records, dest / "website" / f"CodeRim-Preview-{source['version']}-website.zip")
    return {"builder": "rust/apps/site", "languages": ["ko","en"], "providers": 70, "paid": 3,
            "wasmSHA256": records["preview-search.wasm"]["sha256"], "files": len(records),
            "checksumsVerified": len(expected), "deployed": False}


def finish(stage, source, products):
    emit(stage / "evidence/source.json", source)
    files = {key: {"size": row["size"], "sha256": row["sha256"]} for key, row in tree(stage).items()}
    manifest = {
        "format": 1,
        "product": "CodeRim Rust Preview",
        "version": source["version"],
        "hash": "SHA-256",
        "source": {"gitHead": source["gitHead"], "sourceDigest": source["sourceDigest"],
                   "inputCount": len(source["inputs"]), "record": "evidence/source.json",
                   "limitation": "Matching source snapshots establish local input consistency, not build attestation."},
        "products": products,
        "files": files,
    }
    emit(stage / "manifest.json", manifest)
    records = hashes(tree(stage))
    write(stage / "SHA256SUMS", "".join(f"{value}  {name}\n" for name, value in records.items()).encode())
    require(check_sums(stage, set(records)) == records, "final checksums")
    return records


def publish(stage, output, records):
    # A plain rename could replace an existing empty directory. Reserve a new
    # one exclusively, then link each staged file without replacement. The
    # checksum list is the last file published and marks a complete collection.
    output.mkdir(mode=0o700)
    created = []
    try:
        for name in [*sorted(records), "SHA256SUMS"]:
            final = output / name
            final.parent.mkdir(parents=True, exist_ok=True)
            os.link(stage / name, final)
            created.append(name)
        require(check_sums(output, set(records)) == records, "published checksums")
    except BaseException:
        # Never delete anything supplied by a concurrent writer.
        for name in reversed(created):
            final = output / name
            if not final.is_symlink() and final.exists() and final.samefile(stage / name):
                final.unlink()
        for folder in sorted({(output / n).parent for n in created}, key=lambda p: -len(p.parts)):
            while folder.is_relative_to(output):
                try:
                    folder.rmdir()
                except OSError:
                    break
                folder = folder.parent
        raise


def assemble(args):
    roots = [p.resolve(strict=True) for p in (args.mac, args.windows, args.ios, args.relay, args.site)]
    require(len(set(roots)) == 5 and all(p.is_dir() for p in roots), "five separate input folders")
    require(not os.path.lexists(args.output), "existing output")
    output = args.output.resolve()
    require(not any(output.is_relative_to(p) for p in roots), "output inside a candidate")
    source = source_snapshot(ROOT)
    match_source(args.source, source)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".coderim-assembly-", dir=output.parent) as temp:
        stage = Path(temp)
        mac, windows, ios, relay, site = roots
        products = {}
        for key, verify, options in (
            ("macOS", mac_package, (mac, stage, output, source)),
            ("Windows", windows_package, (windows, stage, source)),
            ("iOS", ios_package, (ios, stage, source)),
            ("relay", relay_package, (relay, stage, source)),
            ("website", site_package, (site, stage, source)),
        ):
            print("Checking " + key, flush=True)
            products[key] = {"version": source["version"], **verify(*options)}
        records = finish(stage, source, products)
        match_source(args.source, source)
        require(source_snapshot(ROOT) == source, "source changed during verification")
        publish(stage, output, records)
    print(f"Verified {len(records)} files for {source['version']} including the manifest.")


class Parser(argparse.ArgumentParser):
    def error(self, message):
        self.print_usage(sys.stderr)
        self.exit(2, "Invalid arguments. Use --help for usage.\n")


def main(argv=None):
    parser = Parser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--snapshot", type=Path, metavar="NEW_JSON", help="record build inputs before building")
    parser.add_argument("--source", type=Path, metavar="JSON", help="required pre-build snapshot")
    for platform in ("mac", "windows", "ios", "relay", "site"):
        parser.add_argument("--" + platform, type=Path, metavar="DIR")
    parser.add_argument("--output", type=Path, metavar="NEW_DIR")
    args = parser.parse_args(argv)
    others = [v for k, v in vars(args).items() if k != "snapshot"]
    if (args.snapshot and any(others)) or (not args.snapshot and not all(others)):
        parser.error("snapshot or complete package mode")
    try:
        if args.snapshot:
            require(not os.path.lexists(args.snapshot), "existing source snapshot")
            source = source_snapshot(ROOT)
            emit(args.snapshot, source)
            print(f"Recorded {len(source['inputs'])} build inputs for {source['version']}.")
        else:
            assemble(args)
        return 0
    except Invalid as error:
        print("Verification failed:", error, file=sys.stderr)
    except Exception:
        # Tracebacks, tool stderr and native errors may contain private paths.
        print("Verification failed. Check the input layout, tool availability and output permissions.",
              file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
