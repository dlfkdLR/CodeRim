#!/bin/sh
# Compile the Windows previews without using the user's installation, data or
# credentials. This job does not run a Windows executable or sign a package.
set -eu
if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
    echo "usage: $0 NEW_DIRECTORY [preview|migration-lab]" >&2
    exit 2
fi
output=$1
channel=${2:-preview}
case "$channel" in preview|migration-lab) ;; *) exit 2 ;; esac
case "$output" in
    '') exit 2 ;;
    /*) ;;
    *) output="$PWD/$output" ;;
esac
cd "$(dirname "$0")/../../.."
. ./platform/windows/packaging/mingw-env.sh
if [ -e "$output" ] || [ -L "$output" ]; then
    echo 'Choose a new output directory.' >&2
    exit 1
fi
target_dir=$(cargo metadata --no-deps --format-version 1 --locked |
    python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
for arch in x64 arm64; do
    case "$arch" in
        x64) triple=x86_64-pc-windows-gnullvm ;;
        arm64) triple=aarch64-pc-windows-gnullvm ;;
    esac
    cargo build --locked --release --target "$triple" \
        -p coderim-desktop -p coderim-cli -p coderim-claude-bridge -p coderim-update-worker
    cargo run --locked --release --features packaging -p coderim-update-worker \
        --bin coderim-windows-package -- "$channel" "$triple" "$target_dir/$triple/release" "$output/$arch"
done
