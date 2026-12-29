"""Read-only Windows cross-build audit on a non-Windows host.

Use the repository's normal package checks without requiring or generating
signed packages. The MSIX and MSI inputs are verified as staging trees only.
"""
import argparse
import importlib.util
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
spec = importlib.util.spec_from_file_location("packages", ROOT / "rust/compat/packages.py")
packages = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packages)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("layout", type=Path)
    args = parser.parse_args()
    source = packages.source_snapshot(ROOT)
    packages.match_source(args.snapshot, source)
    results = {}
    for arch in packages.WIN_ARCHES:
        work = args.layout / arch
        stem, portable, store, detail = packages.windows_payload(
            work, arch, source["version"], source
        )
        installer = packages.inventory(work, "msi", arch, detail["version"])
        archive = work / f"{stem}.zip"
        digest = packages.sidecar(archive)
        packages.verify_zip(archive, portable)
        for wix in ("Package.wxs", "Payload.wxs"):
            packages.XML.parse(work / wix)
        results[arch] = {
            **detail,
            "portableFiles": len(portable),
            "msiFiles": len(installer),
            "storeFiles": len(store),
            "zipSHA256": digest,
            "zipBytes": archive.stat().st_size,
        }
    print(json.dumps({"source": source["sourceDigest"], "architectures": results}, indent=2))


if __name__ == "__main__":
    main()
