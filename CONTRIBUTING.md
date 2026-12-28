# Contributing to DiskPilot

Open an issue for a reproducible bug or a proposed workflow change. For security-sensitive findings, use [private vulnerability reporting](https://github.com/InvarGervi123/DiskPilot/security/advisories/new).

1. Fork the repository and create a focused branch from `main`.
2. Build with Rust 1.92 or newer on Arch Linux or CachyOS. See [development setup](README.md#development) for native dependencies.
3. Keep providers independent. Preserve the exact review selection, revalidate eligibility before mutation, and keep privileged policy in the helper.
4. Run formatting, Clippy, tests, and the dependency audit. Provider tests should use temporary fixtures. Use a disposable VM for any privileged end-to-end cleanup test.
5. Describe what changed and how you verified it in the pull request. Redact personal paths, device identifiers, and tokens from logs and screenshots.

Contributions to the DiskPilot source are accepted under [Apache 2.0](LICENSE). See [NOTICE](NOTICE) for the terms of the linked binary distribution.
