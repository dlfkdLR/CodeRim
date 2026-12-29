#!/usr/bin/env python3
"""Check the locked registry inventory and copy package notices for a target."""
import argparse
import csv
import hashlib
import io
import json
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"
INVENTORY = ROOT / "dependencies.csv"
DESKTOP = ("coderim-desktop", "coderim-cli", "coderim-claude-bridge")
TARGETS = {
    "macOS": (DESKTOP + ("coderim-apple-bridge",), ("aarch64-apple-darwin", "x86_64-apple-darwin")),
    "iOS": (("coderim-apple-bridge",), ("aarch64-apple-ios", "aarch64-apple-ios-sim")),
    "Windows": (DESKTOP + ("coderim-update-worker",),
                tuple(f"{arch}-pc-windows-{abi}" for arch in ("x86_64", "aarch64") for abi in ("msvc", "gnullvm"))),
    "Relay": (("coderim-relay",), ("wasm32-unknown-unknown",)),
}


def cargo_graph(target=None):
    command = ["cargo", "metadata", "--locked", "--format-version=1"]
    if target:
        command.extend(["--filter-platform", target])
    else:
        command.append("--all-features")
    data = json.loads(subprocess.check_output(command, cwd=ROOT))
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    return packages, nodes


def product_graph(roots, targets):
    result = {}
    for target in targets:
        packages, nodes = cargo_graph(target)
        work = [k for k, p in packages.items() if p["name"] in roots and not p["source"]]
        if len(work) != len(roots):
            raise ValueError(f"Missing product roots for {target}")
        seen = set()
        while work:
            key = work.pop()
            if key in seen:
                continue
            seen.add(key)
            if packages[key]["source"]:
                result[key] = packages[key]
            for dep in nodes[key]["deps"]:
                if any(item["kind"] != "dev" for item in dep["dep_kinds"]):
                    work.append(dep["pkg"])
    return result


def lock_checksums():
    locked = {}
    text = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
    for block in text.split("[[package]]")[1:]:
        fields = dict(re.findall(r'^(\w+) = "([^"]+)"$', block, flags=re.MULTILINE))
        if "source" not in fields:
            continue
        if fields["source"] != REGISTRY or not re.fullmatch("[0-9a-f]{64}", fields.get("checksum", "")):
            raise ValueError(f"Unverified source for {fields['name']}")
        locked[(fields["name"], fields["version"])] = fields["checksum"]
    return locked


def inventory(packages):
    locked = lock_checksums()
    output = io.StringIO()
    writer = csv.writer(output, lineterminator="\n")
    writer.writerow(["crate", "version", "SPDX", "repository", "registry", "sha256"])
    checked = 0
    for package in sorted(packages.values(), key=lambda p: (p["name"], p["version"])):
        if not package["source"]:
            if ROOT not in Path(package["manifest_path"]).resolve().parents:
                raise ValueError("Path dependency outside workspace")
            continue
        name, version = package["name"], package["version"]
        sha = locked.pop((name, version))
        source = Path(package["manifest_path"]).parent
        archive = source.parents[2] / "cache" / source.parent.name / f"{name}-{version}.crate"
        if not archive.is_file() or hashlib.sha256(archive.read_bytes()).hexdigest() != sha:
            raise ValueError(f"Missing or changed locked archive for {name} {version}")
        if package["source"] != REGISTRY or not package["repository"] or not package["license"]:
            raise ValueError(f"Missing source or license for {name} {version}")
        writer.writerow([name, version, package["license"], package["repository"],
                         f"https://crates.io/crates/{name}/{version}", sha])
        checked += 1
    if locked or not checked:
        raise ValueError(f"Unresolved Cargo.lock entries {list(locked)}")
    print(f"Verified {checked} locked archives, registry origins, repositories and license declarations")
    return output.getvalue()


def texts(package, packages):
    root = Path(package["manifest_path"]).parent
    files = sorted(p for p in root.iterdir() if p.is_file() and p.name.upper().startswith(
        ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")))
    if package.get("license_file"):
        files.append(root / package["license_file"])
    if not files and package["repository"] == "https://github.com/madsmtm/objc2":
        yield (ROOT / "apple/Mac/objc2-LICENSE.md").read_text(encoding="utf-8")
        body = (ROOT.parent / "LICENSE").read_text(encoding="utf-8").split("Permission is hereby granted", 1)[1]
        yield "MIT License\n\n" + "\n".join(package["authors"]) + "\n\nPermission is hereby granted" + body
        return
    if not files and package["name"].startswith("winapi-"):
        parent = next(p for p in packages.values() if p["name"] == "winapi" and p["repository"] == package["repository"])
        yield from texts(parent, packages)
        return
    if not files:
        raise ValueError(f"No license file for product crate {package['name']}")
    for path in dict.fromkeys(files):
        value = path.read_text(encoding="utf-8")
        if not value.strip():
            raise ValueError(f"Empty notice for {package['name']}")
        yield value


def notices(product, destination=None):
    packages = product_graph(*TARGETS[product])
    output = [f"CodeRim Rust Preview · {product}\n", (ROOT.parent / "LICENSE").read_text(encoding="utf-8")]
    for key, p in sorted(packages.items()):
        output.append(f"\n{p['name']} {p['version']} · {p['license']}\n{p['repository']}")
        output.extend(texts(p, packages))
    if destination:
        destination.write_text("\n".join(output) + "\n", encoding="utf-8")
    print(f"{product} dependency graph · {len(packages)} external packages with notices")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="Refresh the checked-in inventory after a dependency review")
    parser.add_argument("--bundle", choices=TARGETS, help="Write notices for just this product")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.bundle:
        if not args.output:
            parser.error("--bundle requires --output")
        notices(args.bundle, args.output)
        return
    actual = inventory(cargo_graph()[0])
    if args.write:
        INVENTORY.write_text(actual, encoding="utf-8")
    if INVENTORY.read_text(encoding="utf-8") != actual:
        raise SystemExit("Dependency inventory changed. Review rust/Cargo.lock and run rust/dependencies.py --write")
    for product in TARGETS:
        notices(product)


if __name__ == "__main__":
    main()
