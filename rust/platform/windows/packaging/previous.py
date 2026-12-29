"""Build an offline previous preview in isolation, without executing a Windows binary.

The 2.1.40 fixture uses current source with genuinely different Cargo, PE,
bootstrap and MSI versions. It is separate from a real archived 2.1.41 MSI.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


WORKSPACE = Path(__file__).resolve().parents[3]
VERSION = "2.1.40"
BUILD = VERSION + "-rust.1"
BINARIES = {
    "coderim-desktop": "CodeRim",
    "coderim-preview": "CodeRimCLI",
    "coderim-update-worker": "CodeRim.UpdateWorker",
    "coderim-claude-bridge": "coderim-claude-bridge",
}
TARGETS = {
    name + "-pc-windows-" + tool: arch
    for name, arch in (("x86_64", "x64"), ("aarch64", "arm64"))
    for tool in ("gnullvm", "msvc")
}


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, value):
    path.write_bytes(json.dumps(value, separators=(",", ":"), ensure_ascii=False).encode("utf-8"))


def copy_inputs(destination, current):
    rust = destination / "rust"
    rust.mkdir()
    # Build from workspace sources only. Never mutate the original workspace,
    # borrow a cached candidate image or copy a profile or a target directory.
    for name in ("apps", "crates", "platform", "compat", "xtask"):
        for path in (WORKSPACE / name).rglob("*"):
            if path.is_symlink():
                raise ValueError("Unrecognized linked input")
            if not path.is_file() or path.suffix not in (".rs", ".toml", ".json", ".md", ".manifest", ".sql"):
                continue
            output = rust / path.relative_to(WORKSPACE)
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, output)
    for name in ("Cargo.toml", "Cargo.lock"):
        source = (WORKSPACE / name).read_text(encoding="utf-8")
        token = f'version = "{current}"'
        if token not in source or BUILD == current:
            raise ValueError("Unexpected workspace version")
        (rust / name).write_text(source.replace(token, f'version = "{BUILD}"'), encoding="utf-8")
    shutil.copyfile(WORKSPACE / "rust-toolchain.toml", rust / "rust-toolchain.toml")
    icon = Path("Windows/src/CodeRim.Windows/Assets/CodeRim.ico")
    (destination / icon).parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(WORKSPACE.parent / icon, destination / icon)
    return rust


def validate_targets(build, target):
    arch = TARGETS[target]
    # A transferred GNU LLVM candidate may be tested with a native MSVC
    # previous build. The machine must agree on both sides of the upgrade.
    if build["channel"] != "preview" or TARGETS.get(build["target"]) != arch or build["architecture"] != arch:
        raise ValueError("The fixture must match the native preview target")
    if tuple(map(int, build["version"].split("."))) <= (2, 1, 40):
        raise ValueError("The previous fixture must be older than the candidate")
    return arch


def previous(layout, target, output):
    build = json.loads((layout / "build.json").read_bytes())
    arch = validate_targets(build, target)
    if output.exists() or output.is_symlink() or not output.parent.is_dir():
        raise ValueError("Select a new fixture directory")
    source = layout / "msi"
    inventory = json.loads((layout / "msi.inventory.json").read_bytes())
    if inventory["version"] != build["version"] or inventory["architecture"] != arch:
        raise ValueError("Incorrect MSI file inventory")
    with tempfile.TemporaryDirectory(prefix="cr-prev-") as temp:
        scratch = Path(temp)
        rust = copy_inputs(scratch, build["build"])
        cargo_target = scratch / "target"
        env = dict(os.environ, CARGO_BUILD_JOBS="2", CARGO_INCREMENTAL="0",
                   CARGO_PROFILE_DEV_DEBUG="0", CARGO_NET_OFFLINE="true",
                   CARGO_TARGET_DIR=str(cargo_target))
        subprocess.run(["cargo", "build", "--offline", "--locked", "--target", target,
                        "-p", "coderim-desktop", "-p", "coderim-cli",
                        "-p", "coderim-update-worker", "-p", "coderim-claude-bridge"],
                       cwd=rust, env=env, check=True)
        output.mkdir()
        old = output / "msi"
        old.mkdir()
        for item in inventory["files"]:
            relative = Path(item["path"])
            if relative.is_absolute() or ".." in relative.parts or (source / relative).is_symlink():
                raise ValueError("Unexpected file in source MSI inventory")
            if sha256(source / relative) != item["sha256"]:
                raise ValueError("Source MSI does not match the inventory")
            dest = old / relative
            dest.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(source / relative, dest)
        for stem, name in BINARIES.items():
            binary = cargo_target / target / "debug" / f"{stem}.exe"
            if sha256(binary) == sha256(source / f"{name}.exe"):
                raise ValueError("Previous executable is identical to the candidate")
            shutil.copyfile(binary, old / f"{name}.exe")
    marker = json.loads((old / "CodeRim.install.json").read_bytes())
    marker["version"] = VERSION
    write_json(old / "CodeRim.install.json", marker)
    write_json(old / "CodeRim.bootstrap.json", {
        "guiSha256": sha256(old / "CodeRim.exe"), "version": VERSION,
        "workerSha256": sha256(old / "CodeRim.UpdateWorker.exe"),
    })
    inventory["version"] = VERSION
    for entry in inventory["files"]:
        path = old / entry["path"]
        entry["size"] = path.stat().st_size
        entry["sha256"] = sha256(path)
    write_json(output / "msi.inventory.json", inventory)
    write_json(output / "build.json", dict(build=BUILD, version=VERSION, architecture=arch, channel="preview"))
    print(f"Built isolated synthetic previous preview {BUILD} for {arch}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("layout", type=Path)
    parser.add_argument("target", choices=sorted(TARGETS))
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    previous(args.layout.resolve(strict=True), args.target, args.output.absolute())
