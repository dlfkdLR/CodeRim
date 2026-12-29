"""Build preview-only distribution artifacts and test them in isolated locations."""
from hashlib import sha256
import json
from pathlib import Path
import plistlib
import re
import shlex
import shutil
import subprocess
import tempfile


def command(*args, **kwargs):
    return subprocess.run([str(arg) for arg in args], check=True, **kwargs)


def digest(path):
    value = sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            value.update(chunk)
    return value.hexdigest()


def build_manifest(work, outputs, version, info):
    """Record local source inputs separately from the repository's base commit."""
    apple = Path(__file__).resolve().parent
    rust = apple.parent
    root = rust.parent
    sources = {rust / name for name in ["Cargo.lock", "Cargo.toml", "rust-toolchain.toml", "dependencies.py"]}
    sources.add(root / "Config/RustPreview.env")
    for output in outputs:
        for name in ("coderim-desktop", "coderim-preview", "coderim-claude-bridge", "libcoderim_apple_bridge"):
            # Cargo's Makefile dep-info lists exact local files, including
            # embedded catalogs and relevant paths outside the workspace.
            declaration = (output / (name + ".d")).read_text().splitlines()[0]
            for token in shlex.split(declaration)[1:]:
                source = Path(token).resolve()
                if source.is_relative_to(root) and source.is_file():
                    sources.add(source)
                    manifest = next((p / "Cargo.toml" for p in source.parents
                                     if p.is_relative_to(rust) and (p / "Cargo.toml").exists()), None)
                    if manifest is not None:
                        sources.add(manifest)
    for glob in ["Mac/*.swift", "Mac/*.command", "Shared/*.swift", "Widgets/*.swift",
                 "mac*.py", "cli_link.py", "widget_sources.py", "xcode_project.py",
                 "Tests/HostSmoke.swift", "Tests/WidgetSmoke.swift", "Tests/widget_fixture.py"]:
        sources.update(apple.glob(glob))
    sources.update((rust / "platform/apple-bridge/include").glob("*"))
    values = {path.relative_to(root).as_posix(): digest(path) for path in sorted(sources) if path.is_file()}
    base = subprocess.run(["git", "rev-parse", "--verify", "HEAD"], cwd=root, capture_output=True, text=True)
    manifest = {
        "version": version, "build": info["CFBundleVersion"], "identifier": info["CFBundleIdentifier"],
        "architectures": sorted(p.parent.name for p in outputs),
        "codeSigning": "ad hoc", "notarized": False, "sparkleFeedConfigured": "SUFeedURL" in info,
        "baseCommit": base.stdout.strip() if base.returncode == 0 else None,
        "inputDigest": sha256(json.dumps(values, sort_keys=True).encode()).hexdigest(),
        "inputs": values,
        "xcode": subprocess.check_output(["xcodebuild", "-version"], text=True).splitlines(),
        "rustc": subprocess.check_output(["rustc", "--version"], cwd=rust, text=True).strip(),
    }
    (work / "macos-build.json").write_text(json.dumps(manifest, indent=2) + "\n")


def create_image(work: Path, app: Path, archive: Path, validate_app):
    """Mount only this candidate, read-only, without opening a Finder window."""
    image = archive.with_suffix(".dmg")
    with tempfile.TemporaryDirectory(dir=work, prefix="image-") as temp:
        staging = Path(temp) / "staging"
        staging.mkdir()
        command("ditto", "--norsrc", "--noextattr", app, staging / app.name)
        (staging / "Applications").symlink_to("/Applications")
        command("hdiutil", "create", "-quiet", "-volname", "CodeRim Preview",
                "-srcfolder", staging, "-format", "UDZO", image)
        command("hdiutil", "verify", "-quiet", image)
        mount = Path(temp) / "volume"
        mount.mkdir()
        mounted = command("hdiutil", "attach", "-nobrowse", "-readonly", "-noautoopen",
                          "-mountpoint", mount, "-plist", image, capture_output=True)
        try:
            entities = plistlib.loads(mounted.stdout)["system-entities"]
            if not any(e.get("mount-point") == str(mount) for e in entities):
                raise RuntimeError("DMG did not mount in its own test directory")
            if (mount / "Applications").readlink() != Path("/Applications"):
                raise RuntimeError("Unexpected Applications shortcut")
            validate_app(mount / app.name)
        finally:
            command("hdiutil", "detach", "-quiet", mount)
    print("PASS read-only DMG, signature and Applications shortcut", image)
    return image


def cask_definition(image: Path, version: str, *, auto_updates=True):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-rust\.[0-9]+", version):
        raise ValueError("Unexpected preview version")
    return f'''cask "coderim-preview" do
  version "{version}"
  sha256 "{digest(image)}"

  url "{image.resolve(strict=True).as_uri()}"
  name "CodeRim Preview"
  desc "Local usage and limits in the menu bar"
  homepage "https://github.com/dlfkdLR/CodeRim"

  auto_updates {"true" if auto_updates else "false"}
  depends_on macos: :sonoma

  app "CodeRim Preview.app"
  binary "#{{appdir}}/CodeRim Preview.app/Contents/Helpers/coderim-preview"
end
'''


def minimal_environment(home, tmp):
    return {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(home),
        "CFFIXED_USER_HOME": str(home),
        "LANG": "en_US.UTF-8",
        "TMPDIR": str(tmp),
        "TZ": "UTC",
    }


def isolated_homebrew(image: Path, cask: Path, version: str, validate_app, *, auto_updates):
    """Run the real Cask installer, with copied Homebrew code and no existing tap."""
    installed_brew = shutil.which("brew")
    if not installed_brew:
        raise RuntimeError("Homebrew is required for --test-homebrew")
    source = Path(installed_brew).resolve()
    library = source.parents[1] / "Library/Homebrew"
    if not (library / "vendor/portable-ruby/current/bin/ruby").is_file():
        raise RuntimeError("Homebrew must have its own portable Ruby installed")
    # Homebrew's sandbox cannot read protected locations such as Documents.
    # Stage the exact same bytes and digest in a private OS temp directory.
    with tempfile.TemporaryDirectory(prefix="coderim-brew-") as temp:
        base = Path(temp).resolve()
        root = base / "prefix"
        home = base / "home"
        apps = base / "Applications"
        tmp = base / "tmp"
        for path in (apps, home, tmp, root / "bin", root / "Library", root / "Cellar", root / "Caskroom"):
            path.mkdir(parents=True)
        brew = root / "bin/brew"
        shutil.copy2(source, brew)
        # Copy the implementation only, never user taps or the installed cellar.
        command("/bin/cp", "-cR", library, root / "Library/Homebrew")
        tap = root / "Library/Taps/coderim/homebrew-preview/Casks"
        tap.mkdir(parents=True)
        local_image = base / image.name
        shutil.copyfile(image, local_image)
        local = cask.read_text().replace(image.as_uri(), local_image.as_uri())
        if local != cask_definition(local_image, version, auto_updates=auto_updates):
            raise RuntimeError("Local cask differs from the packaged candidate")
        (tap / cask.name).write_text(local)
        env = {
            **minimal_environment(home, tmp),
            "HOMEBREW_NO_AUTO_UPDATE": "1",
            "HOMEBREW_NO_INSTALL_FROM_API": "1",
            "HOMEBREW_NO_INSTALL_CLEANUP": "1",
            "HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK": "1",
            "HOMEBREW_NO_ANALYTICS": "1",
            "HOMEBREW_NO_BOOTSNAP": "1",
            "HOMEBREW_NO_ENV_HINTS": "1",
            "HOMEBREW_NO_GITHUB_API": "1",
            "HOMEBREW_CACHE": str(base / "cache"),
            "HOMEBREW_LOGS": str(base / "logs"),
            "HOMEBREW_TEMP": str(tmp),
            "HOMEBREW_CASK_OPTS": "--appdir=" + str(apps),
            "HOMEBREW_MAKE_JOBS": "1",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
        }

        def execute(*args, capture=False):
            return command(brew, *args, env=env, cwd=base, text=True,
                           capture_output=capture, timeout=150).stdout

        for flag, expected in [("--prefix", root), ("--repository", root),
                               ("--cellar", root / "Cellar"), ("--caskroom", root / "Caskroom")]:
            observed = Path(execute(flag, capture=True).strip())
            if observed != expected:
                raise RuntimeError(f"Isolated brew {flag} mismatch: {observed}")
        alias = "coderim/preview/coderim-preview"
        execute("install", "--cask", "--appdir=" + str(apps), alias)
        app = apps / "CodeRim Preview.app"
        validate_app(app)
        cli = root / "bin/coderim-preview"
        if not cli.is_symlink() or cli.resolve() != app / "Contents/Helpers/coderim-preview":
            raise RuntimeError("Homebrew did not link the CLI to the installed preview")
        # Homebrew quarantines its download. Leave that protection intact.
        # Compare with the exact helper exercised in the local ZIP smoke test.
        if digest(cli) != digest(image.parent / "CodeRim Preview.app/Contents/Helpers/coderim-preview"):
            raise RuntimeError("Homebrew changed the CLI")
        if version not in execute("list", "--cask", "--versions", "coderim-preview", capture=True):
            raise RuntimeError("Homebrew reported a different install version")
        execute("uninstall", "--cask", "coderim-preview")
        if app.exists() or cli.is_symlink() or cli.exists():
            raise RuntimeError("The Homebrew uninstall left its app or CLI in place")
        print("PASS isolated Homebrew Cask, app installation, CLI link, version and removal")


def distribution(work, app, archive, version, validate_app, *, test_homebrew=False):
    image = create_image(work, app, archive, validate_app)
    info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
    auto_updates = info["SUAllowsAutomaticUpdates"]
    cask = work / "coderim-preview.rb"
    with cask.open("x") as out:
        out.write(cask_definition(image, version, auto_updates=auto_updates))
    checks = work / "SHA256SUMS"
    checks.write_text("".join(f"{digest(p)}  {p.name}\n" for p in [archive, image, cask, work / "macos-build.json"]))
    command("shasum", "-a", "256", "-c", checks.name, cwd=work)
    if test_homebrew:
        isolated_homebrew(image, cask, version, validate_app, auto_updates=auto_updates)
    else:
        print("SKIP isolated Homebrew install (use --test-homebrew)")
    return image
