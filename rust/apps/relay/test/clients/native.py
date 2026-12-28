"""Compile v1 client codecs without executing an unbounded application or service."""

from pathlib import Path
import json
import shutil
import subprocess

CLIENTS = Path(__file__).resolve().parent
REPO = CLIENTS.parents[4]


def build(directory, core, env):
    directory.mkdir(parents=True, exist_ok=True)
    sources = REPO / "Sources"
    shared = sources / "CodeRimShared"
    old = (sources / "CodeRim/Services/MobileConnectionStore.swift").read_text()
    # Extract the complete unmodified pure function from the @MainActor
    # singleton to avoid invoking defaults, credential storage and monitors.
    start = old.index("    static func snapshot(")
    end = old.index("\n    }", start) + len("\n    }")
    projection = directory / "LegacyProjection.swift"
    projection.write_text("import Foundation\nenum LegacyProjection {\n" + old[start:end] + "\n}\n")
    apple = directory / "Apple"
    subprocess.run(["swiftc", "-o", apple, CLIENTS / "Apple.swift", projection,
                    shared / "MobileModels.swift", shared / "MobileRelayClient.swift",
                    shared / "CompanionSnapshot.swift", sources / "CodeRim/Notch/AgentSession.swift"],
                   check=True, cwd=directory, env=env)
    for name in ("Windows.cs", "Windows.csproj"):
        shutil.copyfile(CLIENTS / name, directory / name)
    (directory / "NuGet.Config").write_text("<configuration><packageSources><clear/></packageSources></configuration>")
    subprocess.run(["dotnet", "build", "Windows.csproj", "-c", "Release", "--nologo",
                    f"-p:CodeRimCoreDir={core.resolve()}", "--configfile", "NuGet.Config"],
                   check=True, cwd=directory, env=env)
    windows = directory / "bin/Release/net10.0/Windows.dll"
    env["LEGACY_WINDOWS"] = str(windows)
    env["LEGACY_APPLE"] = str(apple)
    for profile, command in (("macos", [apple]), ("windows", ["dotnet", windows])):
        source = (REPO / "rust/compat/baseline" / profile / "snapshot.json").read_bytes()
        for action in ["snapshot", "shared"]:
            result = subprocess.run([*command, action], env=env, input=source, capture_output=True, check=True)
            yield profile, action, json.loads(result.stdout)
