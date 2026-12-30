# Contributing

**English** · [한국어](CONTRIBUTING.ko.md)

CodeRim favors small, reviewable changes preserving accounting accuracy, local privacy, native behavior, and the existing [design authority](DESIGN.md).

Build the macOS desktop and CLI in the [Rust workspace](rust/README.md). The [Apple build](rust/apple/README.md) includes the SwiftUI widget and system adapters. The previous macOS app and its release tools are preserved at [v2.1.41](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41).

```sh
python3 -B Scripts/validate_docs.py
python3 -B Tests/Scripts/ci_apple_changes_tests.py
python3 -B Tests/Scripts/ci_required_result_tests.py
python3 -B Scripts/verify_rust.py
Scripts/build_release.sh
```

Run the checks that apply to the changed code. CI selects macOS, iOS and Windows jobs separately and covers shared inputs across platforms. The macOS release build checks Apple Silicon and Intel binaries, widgets and the update ZIP. Maintainers handle [signing and publication](Documentation/RELEASING.md) separately from CI.

Use synthetic numeric parser fixtures. Never commit real session logs, prompts, responses, source content, terminal output, credentials, or private paths. Automated tests must not change an active account. Explain the problem, resulting behavior, affected accounting/privacy contract, and actual validation. Identify native/live-account/CI checks that remain unverified. Preserve unrelated dirty files and avoid unnecessary repeated checks.
