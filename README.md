<div align="center">
  <a href="https://github.com/InvarGervi123/DiskPilot">
    <img src="docs/assets/banner.svg" alt="DiskPilot: disk space manager for Arch Linux and CachyOS" width="100%">
  </a>
  <h1>DiskPilot</h1>
  <p>See what is taking up space, review individual cleanup targets, and decide what to keep.</p>
  <a href="https://github.com/InvarGervi123/DiskPilot/actions/workflows/ci.yml"><img src="https://github.com/InvarGervi123/DiskPilot/actions/workflows/ci.yml/badge.svg?branch=main" alt="Verify workflow status"></a>
  <a href="https://github.com/InvarGervi123/DiskPilot/releases/latest"><img src="https://img.shields.io/github/v/release/InvarGervi123/DiskPilot?color=865bd8" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/source%20license-Apache%202.0-6f48ae" alt="Apache 2.0 source license"></a>
  <a href="#platform-support"><img src="https://img.shields.io/badge/platform-Arch%20%2F%20CachyOS-236786" alt="Arch Linux and CachyOS"></a>
</div>

<p align="center">
  <a href="#installation">Install</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#cleanup-providers">Providers</a> ·
  <a href="#security">Security</a> ·
  <a href="#development">Develop</a>
</p>

## Overview

DiskPilot is a Rust, GTK4, and Libadwaita desktop app for the Arch Linux ecosystem. It displays available space, estimates eligible cleanup, and records disk readings and cleanup outcomes locally in SQLite. The interface supports English and Hebrew with right-to-left layout.

A scan is read-only. Select categories, inspect the exact candidates, uncheck items you want to keep, and confirm before cleanup starts. Restricted system operations require a separate Polkit authorization. Startup settings can always show the app, show it only below a free-space threshold, or disable launch at login.

## Screenshots

These images were captured from the running GTK interface using actual read-only scans on CachyOS. No cleanup was executed to produce them.

<p align="center"><img src="docs/assets/dashboard.png" alt="DiskPilot storage dashboard with available disk space and eight cleanup categories" width="850"></p>

| Select cleanup categories | Review individual targets |
| :---: | :---: |
| <img src="docs/assets/cleanup-selection.png" alt="DiskPilot with the unused packages category selected" width="480"> | <img src="docs/assets/cleanup-preview.png" alt="Cleanup review listing actual candidate package names and estimates" width="480"> |
| **Confirm cleanup** | **History and trends** |
| <img src="docs/assets/confirmation.png" alt="Final cleanup confirmation with Back and Clean selected buttons" width="480"> | <img src="docs/assets/history.png" alt="Storage readings by filesystem and an empty cleanup history" width="480"> |
| **Settings** | **Hebrew RTL** |
| <img src="docs/assets/settings.png" alt="Storage threshold, startup behavior, and language preferences" width="480"> | <img src="docs/assets/hebrew-rtl.png" alt="The DiskPilot dashboard in Hebrew with right-to-left layout" width="480"> |

## Platform support

| Platform | Scope |
| --- | --- |
| CachyOS x86_64 | Native install, GTK Wayland session, Niri XDG Autostart, and read-only Polkit verified. |
| Arch Linux x86_64 | Target platform for the package and Arch-based CI. An interactive Arch desktop install has not been separately verified. |
| Other distributions | Outside the current support scope. The application links against Arch's libalpm. |

Optional providers require their corresponding tools and authorization. Btrfs and Snapper are needed for snapshot cleanup. Docker and Podman are detected separately.

## Installation

### Install the Arch package

Download the package and `SHA256SUMS` from the [v0.1.0 release](https://github.com/InvarGervi123/DiskPilot/releases/tag/v0.1.0) into the same directory. Verify the package before installing it:

```sh
sha256sum --ignore-missing --check SHA256SUMS
sudo pacman -U ./diskpilot-0.1.0-1-x86_64.pkg.tar.zst
```

For a package-managed installation, use `sudo pacman -R diskpilot` to uninstall. DiskPilot stores preferences and history in your user profile.

### Build the Arch package from source

With an Arch build environment installed:

```sh
git clone https://github.com/InvarGervi123/DiskPilot.git
cd DiskPilot
git switch --detach v0.1.0
./scripts/source.sh
cd packaging/arch
makepkg
sudo pacman -U ./diskpilot-0.1.0-1-x86_64.pkg.tar.zst
```

The build needs Rust 1.92 or newer, a C toolchain, pkgconf, GTK ≥ 4.10, Libadwaita ≥ 1.5, SQLite, and pacman/libalpm. The source script creates the archive pinned by the [PKGBUILD](packaging/arch/PKGBUILD). Use the printed package filename if your makepkg compression differs.

`./install.sh` and `./uninstall.sh` support unmanaged installations. Stage a build with `./install.sh --stage DESTDIR target/debug` to inspect its layout without system changes.

## Usage

1. Open **DiskPilot** to scan local volumes. Use the lock button for a read-only inspection of restricted categories.
2. Select categories and choose **Review selection**. Review the exact targets and uncheck items you want to keep.
3. Proceed to **Confirm** and choose **Clean selected** only when you approve the displayed scope. For system changes, authenticate using your desktop Polkit agent.
4. Open **History** to inspect daily storage readings, recorded outcomes, and the observed change in free space.

Run `diskpilot --dry-run` for read-only JSON output. The CLI reports what the invoking user can inspect. Use the GUI's read-only Polkit action for restricted categories.

The installed package ships an XDG Autostart entry. Niri's supported systemd session starts XDG Autostart, and DiskPilot uses a single application instance. A bare compositor session may need an autostart runner and a graphical authentication agent. [Niri session integration](https://niri-wm.github.io/niri/Integrating-niri.html)

## Cleanup providers

| Provider | Eligible targets |
| --- | --- |
| Pacman | Older package archives in configured root-owned cache directories. Keeps the installed version and the three newest distinct versions per package and architecture. |
| AUR | Older archives from standard yay and paru cache locations, with the same version retention. Keeps source trees, clones, and signatures. |
| Btrfs/Snapper | Old unmarked root timeline snapshots. Protects mounted, active, default, manual, and pre/post snapshots, plus the newest three timeline restore points. |
| System journal | Verified persistent system journal archives at least seven days old. |
| Temporary files | User-owned regular files directly under `/tmp` with seven days since their latest observed access, modification, or metadata change. |
| Unused packages | Installed dependencies with no required or optional consumers in the package database. Respects holds and configured ignore rules. |
| Docker and Podman | Untagged, unreferenced images on the local engines. Containers, volumes, networks, tagged images, and build caches stay outside the selection. |

## Architecture

```mermaid
flowchart LR
    UI["GTK4 / Libadwaita app"] --> Scan["Read-only inventory"]
    Scan --> Providers["Independent cleanup providers"]
    UI --> State["Local SQLite history and preferences"]
    UI --> Review["Review target IDs and versions"]
    Review --> Confirm["Explicit destructive confirmation"]
    Confirm --> Local["User-scoped operations"]
    Confirm --> Auth["Polkit authorization"]
    Auth --> Helper["Privileged helper"]
    Local --> Retry["Revalidate the approved selection"]
    Helper --> Retry
    Retry --> Outcome["Per-item results and free-space change"]
    Outcome --> State
```

The GUI runs as the desktop user. The installed helper accepts bounded selection data and handles narrowly scoped system operations. Both executables use shared provider logic. [Architecture and data flow](docs/ARCHITECTURE.md)

## Security

The app starts and scans without permission to delete files. Cleanup requires the final explicit confirmation. The separate Polkit actions for system inspection and cleanup require administrator authentication. File providers check ownership and identity and use descriptor-relative operations, and libalpm verifies the exact package removal set under the package database lock.

The database stores scan readings, selections, outcomes, and settings on the local system. Review [SECURITY.md](SECURITY.md) for trust boundaries and [report vulnerabilities privately](https://github.com/InvarGervi123/DiskPilot/security/advisories/new).

## Verification and limitations

- The installed GTK app, Niri's generated autostart unit, single-instance behavior, read-only Polkit authorization, and eight-provider read-only estimates were verified on CachyOS. A complete logout and login cycle was outside that test.
- Host verification was read-only. The automated suite tests cleanup against isolated fixtures. Live privileged destructive cleanup has not been exercised.
- Estimates are provider-specific. Installed package sizes and shared image layers can differ from freed storage. Snapper sizes depend on Btrfs quota data. Concurrent writes and delayed reclamation affect measured free-space changes.
- Snapshot cleanup covers a supported root Snapper timeline configuration. Docker and Podman cover local images, and some tools and filesystem layouts can make a category unavailable.
- Hebrew covers the application interface. Diagnostic text returned by backend tools can still appear in English.

## Development

```sh
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
cargo build --locked
cargo audit --file Cargo.lock
```

On a graphical session, run the separate GTK confirmation and RTL test using `cargo test --locked --bin diskpilot -- --ignored --test-threads=1`. CI runs it under Xvfb. Build the CLI and helper without the GUI using `cargo build --locked --no-default-features`.

See [CONTRIBUTING.md](CONTRIBUTING.md), [CHANGELOG.md](CHANGELOG.md), and [NOTICE](NOTICE). DiskPilot source, documentation, and artwork use [Apache 2.0](LICENSE). The packaged executables link to libalpm and are distributed under GPL version 3.
