"""Stage app resources and notices from the resolved macOS dependency set."""
from base64 import b64encode
from hashlib import sha256
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
from urllib.request import urlopen

from widget_sources import ROOT, CATALOG

sys.path.insert(0, str(ROOT / "rust"))
import dependencies

# Same upstream SwiftPM binary artifact as the existing pinned 2.9.6 package.
SPARKLE = "https://github.com/sparkle-project/Sparkle/releases/download/2.9.6/Sparkle-for-Swift-Package-Manager.zip"
ARCHIVE_SHA = "8d5fb41d960b43f4a68aa14126bf62b098544ec8d191cdcc73eb14e63a8e7606"
FRAMEWORK_SHA = "5924ebc6297fd2f1b6ac9aed0b16a9fbf8444cc462fc7d205c98b5957aed9bc0"
SIGNER_SHA = "bfb52400c3da18bb4c251ac4818c2c2e1e31c2e649a45b31c11109b6e57b34ad"


def check_hash(path: Path, expected: str):
    if sha256(path.read_bytes()).hexdigest() != expected:
        raise RuntimeError(f"Invalid Sparkle artifact {path.name}")


def sparkle(work: Path):
    # An existing SwiftPM cache is optional. No previous app binary or Xcode
    # project is needed for a fresh build.
    supplied = os.environ.get("CODERIM_SPARKLE_PACKAGE")
    source = Path(supplied) if supplied else ROOT / ".build/coderim-build/artifacts/sparkle/Sparkle"
    if not source.is_dir():
        if supplied:
            raise RuntimeError("CODERIM_SPARKLE_PACKAGE must point to an extracted SwiftPM package")
        source = work / "Sparkle"
        archive = work / "Sparkle.zip"
        with urlopen(SPARKLE, timeout=90) as download, archive.open("xb") as out:
            shutil.copyfileobj(download, out)
        check_hash(archive, ARCHIVE_SHA)
        subprocess.run(["ditto", "-x", "-k", archive, source], check=True)
    framework = source / "Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework"
    signer = source / "bin/sign_update"
    check_hash(framework / "Sparkle", FRAMEWORK_SHA)
    check_hash(signer, SIGNER_SHA)
    subprocess.run(["codesign", "--verify", "--strict", "--deep", framework], check=True)
    info = plistlib.loads((framework / "Resources/Info.plist").read_bytes())
    if info.get("CFBundleShortVersionString") != "2.9.6":
        raise RuntimeError("Unexpected Sparkle version")
    return framework, signer, source / "LICENSE"


def test_archive_signature(signer: Path, candidate: Path):
    # Pass an ephemeral test seed on stdin for every invocation. The shipping
    # account, signing key and Keychain are never consulted by this test.
    key = b64encode(os.urandom(32))

    def invoke(*args):
        return subprocess.run([signer, "--ed-key-file", "-", *args], input=key, capture_output=True)

    signed = invoke("-p", candidate)
    signed.check_returncode()
    signature = signed.stdout.strip()
    invoke("--verify", candidate, signature).check_returncode()
    with tempfile.TemporaryDirectory(prefix="verify-", dir=candidate.parent) as scratch:
        damaged = Path(scratch) / ("different" + candidate.suffix)
        damaged.write_bytes(b"Unrelated preview artifact")
        if invoke("--verify", damaged, signature).returncode == 0:
            raise RuntimeError("Sparkle accepted a different archive")
    print("PASS Sparkle 2.9.6 verifies", candidate.name, "and rejects unrelated bytes")


def notices(product: str):
    # Use the same target graph and license selection as the workspace gate.
    graph = dependencies.product_graph(*dependencies.TARGETS[product])
    sources = []
    for _, package in sorted(graph.items()):
        info = {k: package[k] for k in ["name", "version", "source", "repository", "license"]}
        info["notices"] = {
            f"NOTICE-{index}.txt": value
            for index, value in enumerate(dependencies.texts(package, graph), 1)
        }
        sources.append(info)
    print(f"Bundled {len(sources)} Rust package notices")
    return sources


def stage_resources(resources: Path, sparkle_license: Path):
    resources.mkdir(parents=True)
    shutil.copyfile(ROOT / "Assets/AppIcon.icns", resources / "AppIcon.icns")
    shutil.copyfile(ROOT / "LICENSE", resources / "LICENSE")
    shutil.copyfile(ROOT / "NOTICE", resources / "NOTICE.txt")
    shutil.copyfile(CATALOG, resources / "providers.json")
    original = ROOT / "Sources/CodeRim/Resources"
    logos = resources / "ProviderLogos"
    logos.mkdir()
    for row in json.loads(CATALOG.read_bytes()):
        name = row["logo"]
        if Path(name).name != name or not name.endswith(".svg"):
            raise ValueError("Unexpected logo name")
        source = original / "ProviderLogos" / name
        if not source.exists():
            source = ROOT / "Windows/src/CodeRim.Windows/Assets/ProviderLogos" / name
        shutil.copyfile(source, logos / name)
    licenses = resources / "ThirdPartyLicenses"
    sources = notices("macOS")
    for item in sources:
        folder = licenses / (item["name"] + "-" + item["version"])
        folder.mkdir(parents=True)
        for name, body in item.pop("notices").items():
            (folder / name).write_text(body, encoding="utf-8")
    (licenses / "crates.json").write_text(json.dumps(sources, indent=2) + "\n")
    shutil.copyfile(sparkle_license, licenses / "Sparkle.txt")
    shutil.copyfile(original / "ThirdPartyLicenses/CodexBar.txt", licenses / "CodexBar.txt")
    # Static data mirrors the versioned table compiled into coderim-domain.
    prices = ROOT / "Windows/src/CodeRim.Core/Resources/pricing.json"
    table = (ROOT / "rust/crates/domain/src/pricing.rs").read_text()
    for row in json.loads(prices.read_bytes()):
        if '"' + row["model"] + '"' not in table:
            raise RuntimeError("Price catalog drift")
    shutil.copyfile(prices, resources / "pricing.json")
