# Developer documentation

**English** · [한국어](README.ko.md)

Current developer contracts are listed below; platform scope belongs in [Product](../PRODUCT.md) and the platform guides. The iPhone companion remains unreleased source requiring provisioning and relay configuration. Dated records describe their original runs, not current acceptance.

- [Rust rewrite inventory (Korean working notes)](RustRewrite/README.md) — current features, providers, data flows and scope decisions.
- [Architecture](ARCHITECTURE.md) — ownership, pipelines, persistence, and async boundaries.
- [Refactoring plan](REFACTOR_PLAN.md) — stages, shared behavior contracts, and the Rust decision gate.
- [Usage accounting](USAGE.md) — safe deltas, cache arithmetic, calendar periods, and recovery.
- [Claude](CLAUDE.md) — record identity, streaming reconciliation, status-line bridge, and supported fields.
- [Accounts](ACCOUNTS.md) — supported authentication, switching protocol, concurrency, and verification.
- [Providers](PROVIDERS.md) — catalog mapping, settings, browser sources, and query boundaries.
- [CodexBar strategy](CODEXBAR_STRATEGY.md) — current feature boundaries and provider integration procedure.
- [Token display](PROVIDER_TOKEN_DISPLAY.md) — local tokens versus reported provider units/periods.
- [Provider artwork](PROVIDER_LOGOS.md) — glyph lookup, resource provenance, and rendering checks.
- [CLI and widgets](CLI_WIDGETS.md) — snapshot contract, transport, packaging, and scheduling.
- [Privacy](PRIVACY.md) — what is persisted, memory-only data, optional relay, and permissions.
- [Troubleshooting](TROUBLESHOOTING.md) — current UI paths, schema recovery, and diagnostics.
- [Releasing](RELEASING.md) — contributor builds, immutable release gates, signing, and platform assets.
- [Name transition](REBRANDING.md) — compatibility identities and app migration.
- [Windows](WINDOWS.md) — implemented connections, source/release differences, updates, and verification.
- [iPhone and relay](IPHONE.md) — provisioning, protocol, storage, and delivery constraints.
- [Product scope](../PRODUCT.md) · [Design authority](../DESIGN.md) · [Contributing](../CONTRIBUTING.md) · [Security](../SECURITY.md).

<a id="historical-evidence"></a>

## Dated records

[Release notes](ReleaseNotes/) and [Changelog](../CHANGELOG.md) describe the corresponding versions. Provider/branding audits, archived CodexBar comparisons, full audits, parity/motion/viewport reports, and files named with dates are historical evidence. Their test counts, limitations, old product names, and paths describe that recorded run. They are not current acceptance results. Original records remain available in their original language; current bilingual guides above describe supported behavior.

[User documentation](../docs/README.md)
