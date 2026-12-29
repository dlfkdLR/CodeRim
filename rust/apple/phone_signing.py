"""Isolated preview identifiers. Only a manual development build may enable push."""
from dataclasses import dataclass
from pathlib import Path
import plistlib
import re
import subprocess

IDENTITY = "dev.coderim.CodeRim.RustPreview.Mobile"


def validate_relay(path):
    # Insist on one unambiguous assignment to both preview variables.
    source = Path(path).read_text(encoding="utf-8")
    for field, expected in (("APPLE_BUNDLE_ID", IDENTITY), ("APNS_ENVIRONMENT", "sandbox")):
        values = re.findall(r"^\s*" + field + r"\s*=\s*(.+)$", source, re.MULTILINE)
        if values != ['"' + expected + '"']:
            raise ValueError("Relay and development app disagree on " + field)
    return IDENTITY


@dataclass(frozen=True)
class DevelopmentPush:
    team: str
    phone_profile: str
    live_profile: str

    def __post_init__(self):
        if not re.fullmatch("[A-Z0-9]{10}", self.team):
            raise ValueError("Expected the ten character development team identifier")
        for profile in (self.phone_profile, self.live_profile):
            if not re.fullmatch("[0-9A-Fa-f]{8}(?:-[0-9A-Fa-f]{4}){3}-[0-9A-Fa-f]{12}", profile):
                raise ValueError("Expected an installed development provisioning profile UUID")
        if self.phone_profile.lower() == self.live_profile.lower():
            raise ValueError("Use different development profiles for the app and extension")

    def options(self, work, *, extension):
        options = {
            "CODE_SIGN_STYLE": "Manual", "DEVELOPMENT_TEAM": self.team,
            "CODE_SIGNING_ALLOWED[sdk=iphoneos*]": "YES",
            "CODE_SIGN_IDENTITY[sdk=iphoneos*]": "Apple Development",
            "PROVISIONING_PROFILE_SPECIFIER[sdk=iphoneos*]":
                self.live_profile if extension else self.phone_profile,
        }
        if not extension:
            path = work / "CodeRimPhone.entitlements"
            path.write_bytes(plistlib.dumps({"aps-environment": "development"}))
            options["CODE_SIGN_ENTITLEMENTS"] = str(path)
            options["SWIFT_ACTIVE_COMPILATION_CONDITIONS[sdk=iphoneos*]"] = "$(inherited) CODERIM_HAS_PUSH"
        return options

    def verify(self, bundle, *, extension):
        subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
        data = subprocess.check_output(["codesign", "--display", "--entitlements", "-", "--xml", bundle])
        self.verify_entitlements(plistlib.loads(data), extension=extension)

    def verify_entitlements(self, claims, *, extension):
        bundle = IDENTITY + (".live" if extension else "")
        if (claims.get("com.apple.developer.team-identifier") != self.team
                or claims.get("application-identifier", "").partition(".")[2] != bundle
                or claims.get("get-task-allow") is not True
                or claims.get("aps-environment") != (None if extension else "development")):
            raise ValueError("Unexpected development entitlements for " + bundle)
