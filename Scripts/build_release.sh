#!/usr/bin/env bash
# Compatibility entry point. Building never signs an appcast or publishes a release.
set -euo pipefail
cd "$(dirname "$0")/../rust"
exec python3 -B -u apple/macos.py "$@"
