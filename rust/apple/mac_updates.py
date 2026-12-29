"""Pin preview appcasts and test Sparkle against a signed, loopback-only feed."""
from base64 import b64decode, b64encode
from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import platform
import plistlib
import subprocess
import tempfile
import threading
from urllib.parse import urlsplit
from uuid import uuid4

from mac_distribution import minimal_environment

APPLE = Path(__file__).resolve().parent


def settings(feed, public_key, automatic=False):
    info = {"SUEnableAutomaticChecks": automatic, "SUAutomaticallyUpdate": False,
            "SUAllowsAutomaticUpdates": False}
    if feed is None and public_key is None and not automatic:
        return info
    if not (feed and public_key and len(b64decode(public_key, validate=True)) == 32):
        raise ValueError("A preview feed requires a base64 public key of 32 bytes")
    url = urlsplit(feed)
    segments = url.path.split("/")
    if (url.scheme != "https" or not url.hostname or url.netloc != url.hostname
            or not url.path.endswith(".xml") or "preview" not in segments
            or "." in segments or ".." in segments or any(c in feed for c in "%?#\\")
            or not feed.isascii() or any(c.isspace() for c in feed)):
        raise ValueError("Specify a separate HTTPS appcast under /preview/ with no query or credentials")
    info.update(SUFeedURL=feed, SUPublicEDKey=public_key, SURequireSignedFeed=True,
                SUVerifyUpdateBeforeExtraction=True, SUSignedFeedFailureExpirationInterval=0)
    return info


def service_smoke(work, framework, signer, archive=None):
    # No real app is served, extracted, replaced or launched. Only a fresh
    # synthetic host can download an enclosure. Stop before installer handoff.
    with tempfile.TemporaryDirectory(prefix="updater-smoke-", dir=work) as directory:
        _check_updates(Path(directory).resolve(), framework.resolve(), signer.resolve(), archive)


def _check_updates(base, framework, signer, archive):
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

    def sign_zip(path):
        signature = invoke("-p", path).stdout.strip().decode("ascii")
        invoke("--verify", path, signature)
        return signature

    if archive is not None:
        sign_zip(archive)  # Packaging checks the real artifact but never publishes it to the server.

    def fixture(directory, identifier, version, auto=False):
        bundle = directory / "Synthetic.app"
        contents = bundle / "Contents"
        binary = contents / "MacOS/HostSmoke"
        binary.parent.mkdir(parents=True)
        info = {
            "CFBundleIdentifier": identifier, "CFBundleExecutable": binary.name,
            "CFBundleVersion": version, "CFBundleName": "CodeRim Synthetic",
            "CFBundleShortVersionString": "0.0.1" if version == "1" else "4.0.0",
            "CFBundlePackageType": "APPL", "LSUIElement": True,
            **settings("https://fixture.invalid/preview/appcast.xml", public, auto),
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        subprocess.run(["ditto", "--norsrc", "--noextattr", tool, binary], check=True, env=tools)
        subprocess.run(["codesign", "--force", "--timestamp=none", "--sign", "-", bundle],
                       check=True, env=tools)
        return bundle

    identifier = "dev.coderim.synthetic." + uuid4().hex
    current = fixture(base / "installed", identifier, "1")
    scheduled = fixture(base / "scheduled", "dev.coderim.synthetic." + uuid4().hex, "1", auto=True)
    target = fixture(base / "update", identifier, "40000")
    payload = base / "Synthetic.zip"
    subprocess.run(["ditto", "-c", "-k", "--keepParent", "--norsrc", "--noextattr",
                    target, payload], check=True, env=tools)
    signature = sign_zip(payload)
    good = payload.read_bytes()
    corrupt = good[:-1] + bytes([good[-1] ^ 1])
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
    enclosure = "/preview/Synthetic.zip"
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
        body = corrupt if scenario == "corrupt" else good
        responses[enclosure] = body
        cache = home / "Library/Caches" / identifier
        previous = set(cache.rglob(payload.name))
        with subprocess.Popen([current / "Contents/MacOS/HostSmoke", "download", origin + feed],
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
        appcast.write_text(f"""<?xml version="1.0" encoding="UTF-8"?>
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle" version="2.0">
<channel><title>CodeRim Preview</title>
<item>
<title>CodeRim Preview Synthetic Update</title>
<sparkle:version>40000</sparkle:version>
<sparkle:shortVersionString>4.0.0</sparkle:shortVersionString>
<sparkle:minimumSystemVersion>14.0</sparkle:minimumSystemVersion>
<enclosure url="{origin}{enclosure}" sparkle:edSignature="{signature}"
length="{len(good)}" type="application/octet-stream" />
</item></channel></rss>
""")
        invoke("-p", appcast)
        invoke("--verify", appcast)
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
            download("success")
            run("restart")
            verify(base / "previous.app", "1")
        finally:
            server.shutdown()
            thread.join()
    print("PASS signed retry, synthetic fixture replacement, restart guard and login transitions")


if __name__ == "__main__":
    # Standalone local check. Never fall back to downloading a missing SDK.
    from mac_resources import ROOT, sparkle

    package = ROOT / ".build/coderim-build/artifacts/sparkle/Sparkle"
    os.environ["CODERIM_SPARKLE_PACKAGE"] = os.environ.get("CODERIM_SPARKLE_PACKAGE") or str(package)
    scratch = ROOT / ".build/rust-rewrite"
    scratch.mkdir(exist_ok=True, parents=True)
    framework, signer, _ = sparkle(scratch)
    service_smoke(scratch, framework, signer)
