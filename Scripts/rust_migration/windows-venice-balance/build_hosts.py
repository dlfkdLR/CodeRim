"""Prepare the two quota comparison programs for a single Windows parity job."""
import argparse
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path


HERE = Path(__file__).resolve().parent


def build_hosts(reference, library, destination):
    if destination.exists():
        raise FileExistsError(destination)
    # Publish only a complete pair. Each build has its own MSBuild intermediates.
    with tempfile.TemporaryDirectory(dir=destination.parent) as temporary:
        work = Path(temporary)
        hosts = work / "hosts"

        def build(side, source):
            command = ["dotnet", "build", str(HERE / "Venice.csproj"), "-c", "Release", "-m:1",
                       "--artifacts-path", str(work / (side + "-build")), "-o", str(hosts / side),
                       "-p:CoreProject=" + str(source / "Windows/src/CodeRim.Core/CodeRim.Core.csproj")]
            if side == "candidate":
                command.extend(["-p:CodeRimRustAccounting=true", "-p:CodeRimRustAccountingLibrary=" + str(library)])
            subprocess.run(command, check=True, timeout=240)

        with ThreadPoolExecutor(max_workers=2) as pool:
            public = pool.submit(build, "public", reference.resolve(strict=True))
            candidate = pool.submit(build, "candidate", HERE.parents[2])
            public.result()
            candidate.result()
        hosts.rename(destination)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-source", type=Path, required=True)
    parser.add_argument("--library", type=Path, required=True)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    build_hosts(args.reference_source, args.library.resolve(strict=True), args.destination.resolve())
