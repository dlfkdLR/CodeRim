"""The Rust app uses its own signed channel and never reads the Swift appcast."""
from base64 import b64decode
from pathlib import Path
import re
from urllib.parse import urlsplit


CONFIG = Path(__file__).resolve().parents[2] / "Config/RustPreview.env"
CHANNEL = "rust-preview"


def release_config():
    # Only public release metadata. Never source a shell file during a build.
    data = {}
    for line in CONFIG.read_text().splitlines():
        key, _, value = line.partition("=")
        if key in ("RELEASE_REPOSITORY", "UPDATE_FEED_BRANCH", "SPARKLE_PUBLIC_KEY", "SPARKLE_ACCOUNT"):
            data[key] = value
    if not re.fullmatch(r"[a-zA-Z0-9_-]+/[a-zA-Z0-9_-]+", data["RELEASE_REPOSITORY"]) or not re.fullmatch(
            r"[a-zA-Z0-9_-]+", data["UPDATE_FEED_BRANCH"]):
        raise ValueError("Invalid update repository or branch")
    return data


def channel(mode="automatic", feed=None, public_key=None):
    if mode == "off":
        if feed is not None or public_key is not None:
            raise ValueError("An offline build cannot specify a feed or a key")
        return settings(None, None)
    if mode not in ("automatic", "notify", "manual"):
        raise ValueError("Unknown update mode")
    if feed is None and public_key is None:
        config = release_config()
        repo, branch = config["RELEASE_REPOSITORY"], config["UPDATE_FEED_BRANCH"]
        feed = f"https://raw.githubusercontent.com/{repo}/{branch}/preview/appcast.xml"
        public_key = config["SPARKLE_PUBLIC_KEY"]
    if not feed or not public_key:
        raise ValueError("Specify both a preview feed and its public key")
    return settings(feed, public_key, mode != "manual", mode == "automatic")


def settings(feed, public_key, automatic=False, install=False):
    if type(automatic) is not bool or type(install) is not bool or install and not automatic:
        raise ValueError("Automatic installation requires automatic checks")
    info = {"SUEnableAutomaticChecks": automatic, "SUAutomaticallyUpdate": install,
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
    info.update(SUAllowsAutomaticUpdates=True, SUScheduledCheckInterval=86400,
                SUFeedURL=feed, SUPublicEDKey=public_key, SURequireSignedFeed=True,
                SUVerifyUpdateBeforeExtraction=True, SUSignedFeedFailureExpirationInterval=0)
    return info
