#!/usr/bin/env python3
"""Install or remove an explicitly selected CodeRim Preview CLI link."""
import argparse
from pathlib import Path
import plistlib


def change(app: Path, directory: Path, install: bool):
    contents = app.resolve() / "Contents"
    info = plistlib.loads((contents / "Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != "dev.coderim.CodeRim.RustPreview":
        raise ValueError("Choose the Rust preview app")
    target = contents / "Helpers/coderim-preview"
    if not target.is_file() or target.is_symlink():
        raise ValueError("Missing preview CLI")
    if not directory.is_absolute():
        raise ValueError("Choose an absolute bin directory")
    link = directory / "coderim-preview"
    if link.is_symlink():
        if link.readlink() != target:
            raise FileExistsError("Existing link belongs to a different installation")
        if not install:
            link.unlink()
    elif link.exists():
        raise FileExistsError("An unrelated file occupies the preview CLI path")
    elif install:
        directory.mkdir(parents=True, exist_ok=True)
        link.symlink_to(target)
    return link


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["install", "remove"])
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--bin", type=Path, required=True)
    options = parser.parse_args()
    print(change(options.app, options.bin, options.action == "install"))
