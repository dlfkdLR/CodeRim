#!/usr/bin/env python3
"""Unpack one CodeRim CI artifact after download-artifact has checked its digest."""
import argparse
import os
from pathlib import Path
import re
import shutil
import stat
import tempfile
import zipfile


def _members(archive):
    # These two Windows bundles and the signed menu fixture use portable file
    # names. Reject ambiguous inputs before creating any member on either OS.
    entries = archive.infolist()
    if not 0 < len(entries) <= 1024 or sum(item.file_size for item in entries) > 2 * 1024**3:
        raise ValueError("Unexpected CI artifact size or entry count")
    seen = {}
    for item in entries:
        parts = item.filename.split("/")
        if (item.orig_filename != item.filename or len(item.filename) > 1024 or item.flag_bits & 1
                or item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                or stat.S_IFMT(item.external_attr >> 16) not in (0, stat.S_IFREG)
                or item.external_attr & (stat.FILE_ATTRIBUTE_DIRECTORY | stat.FILE_ATTRIBUTE_REPARSE_POINT)
                or any(not re.fullmatch(r"[A-Za-z0-9_.-]+", part) or part.endswith(".")
                       or re.fullmatch(r"CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9]", part.partition(".")[0], re.I)
                       for part in parts)):
            raise ValueError("Non-portable CI artifact member")
        # Compare each path component as Windows does. The trailing slash
        # distinguishes a parent directory from a regular file at the same path.
        for index in range(1, len(parts) + 1):
            key = "/".join(parts[:index])
            name = key + "/" if index < len(parts) else key
            prior = seen.get(key.lower())
            if prior is not None and (prior != name or index == len(parts)):
                raise ValueError("Ambiguous CI artifact paths")
            seen[key.lower()] = name
    return entries


def unpack(source, destination, *, discard_download=False):
    if discard_download:
        # Only the two large scratch downloads on a fresh hosted Windows runner.
        # The uploaded originals and the separately verified payloads are retained.
        temp = os.environ.get("RUNNER_TEMP")
        if (os.environ.get("GITHUB_ACTIONS") != "true" or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
                or not temp or not source.is_absolute() or source.parent != Path(temp)
                or source.name not in ("raw-packaged", "raw-store") or source.resolve() != source):
            raise ValueError("Expected a dedicated hosted download directory")
    files = list(source.iterdir())
    if (source.is_symlink() or len(files) != 1 or files[0].is_symlink() or not files[0].is_file()
            or os.path.lexists(destination)):
        raise ValueError("Expected a single downloaded artifact and a fresh output directory")
    destination.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(files[0]) as archive, tempfile.TemporaryDirectory(dir=destination.parent) as temp:
        staging = Path(temp) / "payload"
        entries = _members(archive)
        for entry in entries:
            path = staging / entry.filename
            path.parent.mkdir(parents=True, exist_ok=True)
            # Read to EOF for CRC checks. Do not restore permissions or links from the ZIP.
            with archive.open(entry) as data, path.open("xb") as output:
                shutil.copyfileobj(data, output, length=1024 * 1024)
                if output.tell() != entry.file_size:
                    raise ValueError("Incomplete CI artifact member")
        staging.rename(destination)
    if discard_download:
        try:
            files[0].unlink()
        except OSError as error:
            raise RuntimeError("Artifact restored but temporary download cleanup failed") from error
    print(f"Extracted {len(entries)} CI files ({sum(item.file_size for item in entries)} bytes)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--discard-download", action="store_true")
    args = parser.parse_args()
    unpack(args.source, args.destination, discard_download=args.discard_download)
