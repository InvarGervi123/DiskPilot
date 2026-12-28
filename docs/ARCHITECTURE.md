# Architecture

DiskPilot builds two binaries. `diskpilot` owns the GTK application, the user-facing dry run, and locally scoped providers. It refuses to run as root. `diskpilot-helper` accepts only two operations through Polkit. `inspect` returns privileged-provider inventories. `clean` reads a bounded JSON list from standard input and streams one result per target. Each operation uses a separate action with `auth_admin` for an active local session.

## Data flow

1. A worker reads Linux mount information and filesystem counters, then scans each provider independently. The interface receives results on the GTK main loop. It presents an estimate or an explicit unavailable/unknown state for every provider.
2. Overview checkboxes select categories. Review uses a paged list of immutable candidates with individual checkboxes. The final destructive confirmation defaults to Back.
3. The worker stores the approved plan before requesting authorization or changing disk state. An approval contains the category, precise identifier, and state stamp. The helper treats these fields as untrusted.
4. Providers rebuild eligibility from live state. Filesystem providers recheck a device/inode and metadata stamp. Snapshot and image providers recheck engine-native state immediately before each command. Package removal checks package state and the exact prepared removal set while holding libalpm’s transaction lock.
5. Streamed results update the progress bar. SQLite stores the final per-item outcomes with the observed free-space delta. A crash can leave an unfinished history record.

## Modules

| Module | Responsibility |
| --- | --- |
| `storage` | Parses mountinfo, filters volumes, deduplicates the Btrfs mount source, and compares filesystem counters. The overview includes the `/tmp` tmpfs when mounted, marked as tmpfs. |
| `providers::files` | Root-owned package caches and archived system journals, plus user-owned AUR archives and temporary files. Directory traversal and deletion are descriptor-relative. |
| `providers::packages` | Minimal libalpm bindings. Queries installed versions and dependency reasons, respects package holds, and prepares non-recursive removals under the system package lock. |
| `providers::snapshots` | Uses Snapper JSON, Btrfs subvolume IDs, and mount tables. Invokes Snapper for an exact approved ID and checks that the snapshot disappeared after the command. |
| `providers::containers` | Queries local engines as the desktop user. Removes only an approved full image ID with parent pruning disabled. |
| `command` and `auth` | Run fixed absolute executables with separated arguments, bounded output and read-only timeouts. Pass authorized requests over stdio. |
| `state` | SQLite schema version, daily samples, interrupted runs, outcomes, and settings. Installs the per-user login preference atomically using an XDG override. |
| `ui` | GTK and Libadwaita dashboard, review, progress, trends, history, and preferences. All GTK widgets remain on the main thread. |

## Persistence and measurements

The database lives at `${XDG_STATE_HOME:-$HOME/.local/state}/diskpilot/diskpilot.sqlite3`. It stores settings, approved target identifiers, outcomes, and one reading per sampled day per discovered volume for approximately one year. The trends view reads up to 30 recorded days per monitored volume. All data remains local. Provider diagnostics are emitted as structured JSON on stderr and can contain storage paths or engine errors.

File estimates use allocated blocks. Package sizes are installed package sizes. Snapper provides exclusive size when available, and container image sizes include shared layers. The after-minus-before result is the signed net change across comparable mounted volumes. It includes the effects of unrelated writes and can miss delayed reclamation. Interrupted history records retain the original selection and any persisted results.

## Packaging

The helper and policy use matching fixed paths. Packaging delegates staged file installation to the same script as an unmanaged install. For a new version, update both version fields, regenerate the source archive, and copy its SHA-256 into `PKGBUILD`. The archive omits `PKGBUILD` so its checksum can be pinned independently.

## Upstream interfaces

- [Polkit pkexec](https://man.archlinux.org/man/pkexec.1) and [Polkit actions](https://polkit.pages.freedesktop.org/polkit/polkit.8.html)
- [libalpm transactions](https://man.archlinux.org/man/libalpm_trans.3.en) and [transaction hooks](https://man.archlinux.org/man/alpm-hooks.5.en)
- [Snapper CLI](https://man.archlinux.org/man/snapper.8) and [snapshot D-Bus protocol](https://github.com/openSUSE/snapper/blob/master/doc/dbus-protocol.txt)
- [systemd journal file format](https://systemd.io/JOURNAL_FILE_FORMAT/)
- [Docker image removal](https://docs.docker.com/reference/cli/docker/image/rm/) and [Podman image removal](https://docs.podman.io/en/stable/markdown/podman-rmi.1.html)
