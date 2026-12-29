#!/bin/bash
# Rebuild the 2.1.41 importer in isolation. This binary is never part of the Rust product.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/../../../.."
out="$PWD/.build/rust-rewrite/mac-baseline"
mkdir -p "$out"
swiftc -parse-as-library -O -package-name CodeRim -emit-module -emit-library -static -module-name CodeRimUsageCore \
    -emit-module-path "$out/CodeRimUsageCore.swiftmodule" Sources/CodeRimUsageCore/*.swift -o "$out/libCodeRimUsageCore.a"
swiftc -parse-as-library -O -package-name CodeRim -I "$out" -L "$out" -lCodeRimUsageCore -I Sources/CSQLite \
    Sources/CodeRim/App/AppPaths.swift \
    Sources/CodeRim/{Domain/{AnalyticsModels,PartialEvidence,SourceCheckpoint,UsageProvider},Persistence/{SQLiteDatabase,SQLiteSchema}}.swift \
    Sources/CodeRim/Sources/{SourceImportSession,SourceIntegrityReader,SourceReadSnapshot,UsageStorageIdentity,CodexSourceDiscovery,CodexAnalyticsNames,CodexUsageCollector}.swift \
    Sources/CodeRim/Notch/{AgentSession,CodexProfile,CodexStore,NotchSQLiteStore,CodexChatTitle}.swift Sources/CodeRim/Utilities/TranscriptLines.swift \
    Sources/CodeRimShared/CompanionSnapshot.swift \
    "$here/Reference.swift" -o "$out/mac-baseline"
