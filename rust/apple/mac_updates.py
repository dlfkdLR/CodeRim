"""Pin preview appcasts and test Sparkle against a signed, loopback-only feed."""
from base64 import b64encode
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import platform
import plistlib
import subprocess
import tempfile
import threading
from uuid import uuid4

from mac_distribution import minimal_environment
from mac_channel import settings
from mac_appcast import release_url, sign_feed

APPLE = Path(__file__).resolve().parent


def service_smoke(work, framework, signer, archive=None, *, test_installer=False):
    # No real app is served, extracted, replaced or launched. Only a fresh
    # synthetic host can download an enclosure. CI stops before installer handoff.
    with tempfile.TemporaryDirectory(prefix="updater-smoke-", dir=work) as directory:
        _check_updates(Path(directory).resolve(), framework.resolve(), signer.resolve(), archive, test_installer)


def _check_updates(base, framework, signer, archive, test_installer):
    tool = base / "HostSmoke"
    subprocess.run([
        "xcrun", "--sdk", "macosx", "swiftc", "-O", "-parse-as-library",
        "-target", platform.machine() + "-apple-macosx14.0",
        "-swift-version", "6", "-warnings-as-errors", "-F", framework.parent,
        "-framework", "Sparkle", "-Xlinker", "-rpath", "-Xlinker", framework.parent,
        APPLE / "Mac/HostServices.swift", APPLE / "Tests/HostSmoke.swift", "-o", tool,
    ], check=True)
    key = b64encode(os.urandom(32))
    tools = minimal_environment(base, base)
    public = subprocess.run([tool, "public"], input=key, check=True, capture_output=True,
                            env=tools).stdout.strip().decode("ascii")

    def invoke(*args, required=True):
        return subprocess.run([signer, "--ed-key-file", "-", *args], input=key, check=required,
                              capture_output=True, env=tools)

    if archive is not None:
        # Test release preparation with the actual package and a disposable key.
        # Never publish this feed or serve this package on the fixture server.
        info = plistlib.loads((archive.parent / "CodeRim Preview.app/Contents/Info.plist").read_bytes())
        version = info["CodeRimPreviewVersion"]
        sign_feed(base / "candidate.xml", version, info["CFBundleVersion"], release_url(version), archive, invoke)

    def fixture(directory, identifier, version, auto=False, install=False):
        bundle = directory / "Synthetic.app"
        contents = bundle / "Contents"
        binary = contents / "MacOS/HostSmoke"
        binary.parent.mkdir(parents=True)
        info = {
            "CFBundleIdentifier": identifier, "CFBundleExecutable": binary.name,
            "CFBundleVersion": version, "CFBundleName": "CodeRim Synthetic",
            "CFBundleShortVersionString": "0.0.1" if version == "1" else "4.0.0",
            "CFBundlePackageType": "APPL", "LSUIElement": True,
            **settings("https://fixture.invalid/preview/appcast.xml", public, auto, install),
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        subprocess.run(["ditto", "--norsrc", "--noextattr", tool, binary], check=True, env=tools)
        subprocess.run(["codesign", "--force", "--timestamp=none", "--sign", "-", bundle],
                       check=True, env=tools)
        return bundle

    def pair(name, automatic):
        root = base / name
        identifier = "dev.coderim.synthetic." + uuid4().hex
        current = fixture(root / "installed", identifier, "1", auto=automatic, install=automatic)
        target = fixture(root / "update", identifier, "40000")
        payload = root / "CodeRim-Preview-4.0.0-rust.1-macOS-universal.zip"
        subprocess.run(["ditto", "-c", "-k", "--keepParent", "--norsrc", "--noextattr",
                        target, payload], check=True, env=tools)
        return identifier, current, payload, payload.read_bytes()

    identifier, current, payload, good = pair("manual", False)
    scheduled = fixture(base / "scheduled", "dev.coderim.synthetic." + uuid4().hex, "1", auto=True)
    paths = []
    responses = {}

    class LocalFeed(BaseHTTPRequestHandler):
        def do_GET(self):
            paths.append(self.path)
            if self.path not in responses:
                self.send_error(404)
                return
            body = responses[self.path]
            self.send_response(200)
            mime = "application/zip" if self.path.endswith(".zip") else "application/rss+xml"
            self.send_header("Content-Type", mime)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    feed = "/preview/appcast.xml"
    invalid = "/preview/invalid.xml"
    enclosure = "/preview/" + payload.name
    home = base / "home"
    home.mkdir()

    def verify(bundle, version):
        subprocess.run(["codesign", "--verify", "--strict", "--deep",
                        f'-R=identifier "{identifier}"', bundle], check=True, env=tools)
        info = plistlib.loads((bundle / "Contents/Info.plist").read_bytes())
        if info["CFBundleVersion"] != version or info["SUPublicEDKey"] != public:
            raise RuntimeError("Unexpected update version or key")

    def run(mode, path=feed):
        bundle = scheduled if mode == "auto" else current
        paths.clear()
        subprocess.run([bundle / "Contents/MacOS/HostSmoke", mode, origin + path],
                       env=minimal_environment(home, home), check=True, cwd=home, timeout=35)
        if paths != [path]:
            raise RuntimeError(f"Unexpected Sparkle test requests: {paths}")

    def download(scenario):
        # Pause at the public didDownloadUpdate callback. Sparkle's installer
        # agents are submitted to the user launchd domain and do not inherit
        # the disposable HOME. Only this test process handles the staged ZIP.
        paths.clear()
        body = good[:-1] + bytes([good[-1] ^ 1]) if scenario == "corrupt" else good
        responses[enclosure] = body
        mode = "install" if scenario == "success" else "download"
        cache = home / "Library/Caches" / identifier
        previous = set(cache.rglob(payload.name))
        with subprocess.Popen([current / "Contents/MacOS/HostSmoke", mode, origin + feed],
                              env=minimal_environment(home, home), cwd=home,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as host:
            if host.stdout.readline() != "downloaded\n" or paths != [feed, enclosure]:
                raise RuntimeError(f"Unexpected Sparkle download: {paths}")
            received, = set(cache.rglob(payload.name)) - previous
            if received.read_bytes() != body:
                raise RuntimeError("Sparkle downloaded different bytes")
            verified = invoke("--verify", received, signature, required=False).returncode == 0
            if verified != (scenario != "corrupt"):
                raise RuntimeError("Unexpected enclosure signature result")
            verify(current, "1")
            if verified:
                stage = base / ("staging-" + scenario)
                subprocess.run(["ditto", "-x", "-k", received, stage], check=True, env=tools)
                candidate = stage / current.name
                verify(candidate, "40000")
                # Substitute a contained disk replacement for Sparkle's
                # external installer, preserving the old bundle for rollback.
                backup = base / "previous.app"
                if scenario == "interrupted":
                    candidate.rename(stage / "withdrawn.app")
                current.rename(backup)
                try:
                    candidate.rename(current)
                except OSError as error:
                    backup.rename(current)
                    if scenario != "interrupted" or not isinstance(error, FileNotFoundError):
                        raise
            host.stdin.write("replaced\n" if scenario == "success" else "kept\n")
            host.stdin.flush()
            if host.wait(timeout=35) != 0 or paths != [feed, enclosure]:
                raise RuntimeError("Running host failed its replacement checks")
        verify(current, "40000" if scenario == "success" else "1")

    with HTTPServer(("127.0.0.1", 0), LocalFeed) as server:
        origin = f"http://127.0.0.1:{server.server_port}"
        appcast = base / "appcast.xml"
        signature = sign_feed(appcast, "4.0.0-rust.1", "40000", origin + enclosure, payload, invoke)
        damaged = base / "invalid.xml"
        damaged.write_bytes(appcast.read_bytes().replace(b">40000<", b">41000<"))
        if invoke("--verify", damaged, required=False).returncode == 0:
            raise RuntimeError("Sparkle accepted a changed feed")
        responses.update({feed: appcast.read_bytes(), invalid: damaged.read_bytes()})
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            run("manual")
            run("auto")
            run("invalid", invalid)
            download("corrupt")
            print("PASS changed download rejected by sign_update, host remains usable")
            download("interrupted")
            print("PASS missing staged update restores the original fixture")
            # Sparkle stores decisions by bundle ID. A new installation must have
            # a distinct ID from the host whose checks were disabled above.
            identifier, current, payload, good = pair("automatic", True)
            appcast = payload.parent / "appcast.xml"
            signature = sign_feed(appcast, "4.0.0-rust.1", "40000", origin + enclosure, payload, invoke)
            responses[feed] = appcast.read_bytes()
            download("success")
            print("PASS automatic signed download without user input, isolated replacement and restart guard")
            run("restart")
            verify(base / "previous.app", "1")
            if test_installer:
                import time
                identifier, current, payload, good = pair("installer", True)
                appcast = payload.parent / "appcast.xml"
                sign_feed(appcast, "4.0.0-rust.1", "40000", origin + enclosure, payload, invoke)
                responses.update({feed: appcast.read_bytes(), enclosure: good})
                paths.clear()
                subprocess.run([current / "Contents/MacOS/HostSmoke", "installer", origin + feed],
                               env=minimal_environment(home, home), cwd=home, check=True, timeout=45)
                if paths != [feed, enclosure]:
                    raise RuntimeError("Unexpected requests in the real installer test")
                deadline = time.monotonic() + 35
                while time.monotonic() < deadline:
                    try:
                        data = (current / "Contents/Info.plist").read_bytes()
                        if plistlib.loads(data)["CFBundleVersion"] == "40000":
                            break
                    except FileNotFoundError:
                        pass
                    time.sleep(0.25)
                verify(current, "40000")
                run("restart")
                print("PASS Sparkle installer replaced the synthetic app on quit and restart verified the new build")
        finally:
            server.shutdown()
            thread.join()
    print("PASS signed retry, synthetic fixture replacement, restart guard and login transitions")


if __name__ == "__main__":
    # Standalone local check. Never fall back to downloading a missing SDK.
    import argparse
    from mac_resources import ROOT, sparkle

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-installer", action="store_true", help="Run the real Sparkle installer against a temporary app")
    args = parser.parse_args()

    package = ROOT / ".build/coderim-build/artifacts/sparkle/Sparkle"
    os.environ["CODERIM_SPARKLE_PACKAGE"] = os.environ.get("CODERIM_SPARKLE_PACKAGE") or str(package)
    scratch = ROOT / ".build/rust-rewrite"
    scratch.mkdir(exist_ok=True, parents=True)
    framework, signer, _ = sparkle(scratch)
    service_smoke(scratch, framework, signer, test_installer=args.test_installer)
