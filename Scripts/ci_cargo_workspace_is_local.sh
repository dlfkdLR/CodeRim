#!/usr/bin/env bash
set -euo pipefail

# A Cargo input reached through a link can change outside its usual platform directory.
# Inspect Git trees without following links into the checkout or the runner filesystem.
for revision in "$1" HEAD; do
  git ls-tree -r "$revision" -- Rust .cargo rust-toolchain rust-toolchain.toml |
    awk '$1 == "120000" || $1 == "160000" { linked=1 } END { exit linked }'
done
