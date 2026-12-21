#!/usr/bin/env bash
set -euo pipefail

base=${1:-}
windows=true
if [[ -n "$base" && ! "$base" =~ ^0+$ ]] &&
  git diff --quiet --no-renames --ignore-submodules=none "$base" HEAD -- \
    Windows ':(exclude)Windows/README.md' ':(exclude)Windows/README.ko.md' \
    .cargo/config .cargo/config.toml rust-toolchain rust-toolchain.toml \
    Rust/Cargo.toml Rust/Cargo.lock ':(glob)Rust/*/Cargo.toml' ':(glob)Rust/*.rs' Rust/src \
    Rust/bridge/src Rust/bridge/build.rs Rust/windows-cli ':(exclude)Rust/windows-cli/README.md' \
    Rust/THIRD-PARTY-NOTICES.txt LICENSE NOTICE Documentation/WINDOWS.md Config/Release.env \
    Sources/CodeRim/Resources/ProviderScripts Tests/Fixtures .gitattributes \
    .github/workflows/windows.yml Scripts/ci_windows_changes.sh Scripts/ci_required_result.sh Scripts/ci_cargo_workspace_is_local.sh Scripts/ci_unpack_artifact.py 2>/dev/null &&
  # Cargo discovers target names in every workspace member, including the unbuilt Apple crates.
  git diff --quiet --no-renames --ignore-submodules=none --diff-filter=ADT "$base" HEAD -- \
    Rust/{cli,widget}/src/{bin,lib.rs,main.rs} Rust/{examples,benches,tests} \
    Rust/{bridge,cli,widget,windows-cli}/{examples,benches,tests} 2>/dev/null; then
  if git diff --quiet --no-renames --ignore-submodules=none "$base" HEAD -- . 2>/dev/null; then
    windows=false
  elif [[ $? -eq 1 ]] && bash "$(dirname "${BASH_SOURCE[0]}")/ci_cargo_workspace_is_local.sh" "$base"; then
    windows=false
  fi
fi
printf 'windows=%s\n' "$windows"
