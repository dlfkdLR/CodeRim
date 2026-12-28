#!/bin/bash
# Optional differential test. Uses only a local, pinned Debug reference build.
# No code from this test or the old provider package is linked into Rust.
set -eu
cd "$(dirname "$0")/../../../.."
legacy="$PWD/.build/coderim-build"
debug="$legacy/out/Products/Debug"
tests="$PWD/rust/crates/providers/tests"
pinned=51ed16bdd3abe35ec53af99818e1b5f0d2a631d3
if [ "$(git -C "$legacy/checkouts/CodexBar" rev-parse HEAD)" != "$pinned" ] || [ ! -f "$debug/CodexBarCore.o" ]; then
  echo 'Build the pinned CodeRim macOS Debug reference first.' >&2
  exit 1
fi
temporary="$(mktemp -d -t coderim-reference)"
trap 'rm -rf "$temporary"' EXIT
cp -R "$debug/CodexBar_CodexBarCore.bundle" "$temporary/"
xcrun swiftc -parse-as-library -target "$(uname -m)-apple-macosx14" -I "$debug" \
  -Xcc "-fmodule-map-file=$legacy/out/Intermediates.noindex/GeneratedModuleMaps/CQuickJS.modulemap" \
  -o "$temporary/report" "$debug"/{CodexBarCore,CQuickJS,SweetCookieKit,Logging,Crypto}.o "$tests/mac-reference.swift"
# Block all socket traffic even if the old implementation attempts to bypass
# the in-memory fixture transport. Give Foundation an empty home and caches.
env -i HOME="$temporary" TMPDIR="$temporary" CFFIXED_USER_HOME="$temporary" TZ=UTC \
    SWIFT_TESTING=1 CODEXBAR_TEST_SESSION_FILE_ISOLATION=1 \
    /usr/bin/sandbox-exec -p '(version 1) (allow default) (deny network*)' \
    "$temporary/report" "$tests/fixtures" "$PWD/rust/crates/contracts/resources/providers.json"
node "$tests/script-reference.mjs" --mac
