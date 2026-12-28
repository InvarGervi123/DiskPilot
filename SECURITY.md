# Security policy

## Reporting a vulnerability

Report vulnerabilities through GitHub's private vulnerability reporting. Include technical details in the private report. [Report a vulnerability](https://github.com/InvarGervi123/DiskPilot/security/advisories/new) Include the DiskPilot and OS versions, affected provider, expected result, and the smallest safe reproduction. Use a temporary fixture or disposable VM and redact personal paths and logs.

The latest released revision is the supported version. Updates to Arch system libraries and provider tools are distributed by the operating system.

## Invariants

- Running, scanning, logging in, and setting a threshold never approve cleanup. Only the explicit final review confirmation submits a selection. System changes also require Polkit authentication for the clean action.
- The GUI runs as the desktop user. The installed helper has neither setuid bits nor Linux capabilities. Both Polkit actions use the exact installed path and first argument, and use fresh administrator authentication in an active local session. Caller-supplied command paths, flags, configurations, and retention policies are outside the helper protocol.
- System file operations require trusted ownership and permissions on each path component. They skip links and special files, verify a fresh inventory and metadata, and open directories without following symlinks. The candidate name is atomically moved into a private same-filesystem directory under a pinned directory descriptor. The moved inode is checked before unlinking. If it differs, the helper attempts to restore the original name with no replacement. A restore conflict preserves the moved entry in quarantine and reports its path.
- The package transaction locks the database before recomputing orphans, compares the prepared removal set with the exact approved names, and uses normal libalpm dependency checks and configured hooks. No recursive or forced package removal is enabled.
- Snapshot cleanup is limited to unmarked root timeline snapshots in a root-only Snapper configuration. DiskPilot checks mounted subvolume IDs in observable process namespaces and fails closed if it cannot inspect required mount information. Snapper also filters current, active, and default snapshots. Use Snapper userdata or remove the timeline cleanup assignment to reserve a rollback point.
- Container cleanup uses local engine state, exact IDs, no force, and no parent pruning. DiskPilot never connects to a configured remote Docker context. A successful inventory cannot necessarily predict another client changing state immediately afterward.
- Automated tests operate on isolated fixtures. Live system cleanup requires an installed helper and interactive authorization. No test invokes it against a live host.

## Trust boundaries

DiskPilot relies on the kernel, Polkit, administrator-owned configurations, installed provider binaries, and the standard engine and Snapper guards. The same Unix user can modify its own SQLite data or interrupt its own process. A Docker socket can confer equivalent privileges to root under the engine's access model, so DiskPilot uses it only if the session already has access.

An external administrator can modify mounts, Snapper configuration, package hooks, or application files concurrently. DiskPilot checks immediately before each operation, but cannot serialize external administrator changes with a Snapper CLI or container-engine call. Package hooks and scriptlets are managed by pacman and can perform additional administrator-configured actions. Test privileged operations in a disposable environment with only the intended hooks and fixtures.
