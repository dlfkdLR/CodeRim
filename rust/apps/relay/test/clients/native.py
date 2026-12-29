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
    # The pure v2.1.41 projection is a fixture. It works in shallow clones
    # without the previous app, defaults, credential stores or monitors.
    projection = CLIENTS / "LegacyProjection.swift"
    apple = directory / "Apple"
    subprocess.run(["swiftc", "-o", apple, CLIENTS / "Apple.swift", projection,
                    shared / "MobileModels.swift", shared / "MobileRelayClient.swift",
                    shared / "CompanionSnapshot.swift"],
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
