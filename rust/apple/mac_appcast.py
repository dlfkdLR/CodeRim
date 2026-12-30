#!/usr/bin/env python3
"""Prepare a signed Rust preview appcast locally. Publication is a separate step."""
import argparse
from base64 import b64decode
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as XML

from mac_channel import CHANNEL, channel, release_config


def write_feed(path, version, build, url, length, signature):
    if len(b64decode(signature, validate=True)) != 64 or length <= 0:
        raise ValueError("Missing signed archive")
    ns = "http://www.andymatuschak.org/xml-namespaces/sparkle"
    XML.register_namespace("sparkle", ns)
    rss = XML.Element("rss", version="2.0")
    feed = XML.SubElement(rss, "channel")
    XML.SubElement(feed, "title").text = "CodeRim Preview"
    item = XML.SubElement(feed, "item")
    XML.SubElement(item, "title").text = f"CodeRim Preview {version}"
    for name, value in [("channel", CHANNEL), ("version", build), ("shortVersionString", version),
                        ("minimumSystemVersion", "14.0")]:
        XML.SubElement(item, f"{{{ns}}}{name}").text = value
    XML.SubElement(item, "enclosure", {"url": url, f"{{{ns}}}edSignature": signature,
                                      "length": str(length), "type": "application/octet-stream"})
    XML.indent(rss)
    with path.open("xb") as stream:
        XML.ElementTree(rss).write(stream, encoding="UTF-8", xml_declaration=True)


def sign_feed(path, version, build, url, archive, invoke):
    """Sign and verify both artifacts using the supplied Sparkle command."""
    signature = invoke("-p", archive).stdout.strip().decode("ascii")
    invoke("--verify", archive, signature)
    write_feed(path, version, build, url, archive.stat().st_size, signature)
    invoke("-p", path)
    invoke("--verify", path)
    return signature


def release_url(version):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-rust\.[1-9][0-9]*", version):
        raise ValueError("Expected a version such as 2.1.41-rust.1")
    repo = release_config()["RELEASE_REPOSITORY"]
    name = f"CodeRim-Preview-{version}-macOS-universal.zip"
    return f"https://github.com/{repo}/releases/download/v{version}/{name}"


def check_candidate(work):
    import macos
    sys.path.insert(0, str(macos.RUST))
    from compat.packages import tree, verify_zip

    app = work / "CodeRim Preview.app"
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    version = info["CodeRimPreviewVersion"]
    url = release_url(version)
    archive = work / url.rsplit("/", 1)[1]
    if archive.is_symlink() or not archive.is_file():
        raise ValueError("Missing Universal preview archive")
    # Require the exact preview identity, feed, key, version and signed binaries.
    macos.verify(app, version, channel())
    verify_zip(archive, tree(app, mac=True), app.name, modes=True)
    return archive, version, info["CFBundleVersion"], url


def prepare(work):
    from mac_resources import check_hash, sparkle

    archive, version, build, url = check_candidate(work)
    config = release_config()
    dest = work / "preview/appcast.xml"
    if dest.exists() or dest.parent.is_symlink():
        raise ValueError("Choose a fresh build directory for the appcast")
    with tempfile.TemporaryDirectory(dir=work) as tmp:
        _, signer, _ = sparkle(Path(tmp))
        lookup = signer.with_name("generate_keys")
        check_hash(lookup, "2d18ed3a9c744e58150513d9b2e3c2eb76fd0b9621e3e4678d46dd972547e8fe")
        account = ["--account", config["SPARKLE_ACCOUNT"]]
        key = subprocess.check_output([lookup, *account, "-p"], text=True).strip()
        if key != config["SPARKLE_PUBLIC_KEY"]:
            raise ValueError("The Sparkle account does not match the preview public key")
        def invoke(*args):
            return subprocess.run([signer, *account, *args], check=True, stdout=subprocess.PIPE)

        xml = Path(tmp) / "appcast.xml"
        sign_feed(xml, version, build, url, archive, invoke)
        dest.parent.mkdir(exist_ok=True)
        with dest.open("xb") as stream:
            stream.write(xml.read_bytes())
    print("Signed feed", dest)
    print("Expected archive URL", url)
    print("Expected feed URL", channel()["SUFeedURL"])


if __name__ == "__main__":
    sys.dont_write_bytecode = True
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="Output folder of macos.py")
    parser.add_argument("--check-only", action="store_true", help="Verify the build without accessing Keychain")
    args = parser.parse_args()
    if args.check_only:
        print("Verified preview candidate for", check_candidate(args.build.resolve())[3])
    else:
        prepare(args.build.resolve())
