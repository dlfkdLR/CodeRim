#!/bin/bash
# Rebuild the 2.1.41 importer in isolation. This binary is never part of the Rust product.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/../../../.."
out="$PWD/.build/rust-rewrite/mac-baseline"
mkdir -p "$out"
# v2.1.41, the last Swift desktop release. Only its read-only collector
# participates in this compatibility test. Never build its app or helper.
revision=14c332b30fd35cd266b40a4f9384b4b065b63707
if ! git cat-file -e "$revision^{commit}" 2>/dev/null; then
    echo "Fetch the reference first with: git fetch origin tag v2.1.41" >&2
    exit 1
fi
scratch="$(mktemp -d "$out/source.XXXXXXXX")"
trap 'rm -rf "$scratch"' EXIT
git archive "$revision" Sources/CodeRimUsageCore Sources/CodeRimShared Sources/CSQLite Sources/CodeRim | tar -xf - -C "$scratch"
cd "$scratch"
swiftc -parse-as-library -O -package-name CodeRim -emit-module -emit-library -static -module-name CodeRimUsageCore \
    -emit-module-path "$out/CodeRimUsageCore.swiftmodule" Sources/CodeRimUsageCore/*.swift -o "$out/libCodeRimUsageCore.a"
swiftc -parse-as-library -O -package-name CodeRim -I "$out" -L "$out" -lCodeRimUsageCore -I Sources/CSQLite \
    Sources/CodeRim/App/AppPaths.swift \
    Sources/CodeRim/{Domain/{AnalyticsModels,PartialEvidence,SourceCheckpoint,UsageProvider},Persistence/{SQLiteDatabase,SQLiteSchema}}.swift \
    Sources/CodeRim/Sources/{SourceImportSession,SourceIntegrityReader,SourceReadSnapshot,UsageStorageIdentity,CodexSourceDiscovery,CodexAnalyticsNames,CodexUsageCollector}.swift \
    Sources/CodeRim/Notch/{AgentSession,CodexProfile,CodexStore,NotchSQLiteStore,CodexChatTitle}.swift Sources/CodeRim/Utilities/TranscriptLines.swift \
    Sources/CodeRimShared/CompanionSnapshot.swift \
    "$here/Reference.swift" -o "$out/mac-baseline"
