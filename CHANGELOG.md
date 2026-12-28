# Changelog

## 0.1.0

- Added a GTK4 and Libadwaita storage dashboard with English and Hebrew RTL interfaces.
- Added reviewable candidates for Pacman, AUR, Snapper, the system journal, temporary files, unused packages, Docker, and Podman.
- Added exact item selection, a separate destructive confirmation, progress reporting, SQLite history, and volume trends.
- Added read-only JSON output, configurable XDG Autostart, and separate Polkit actions for inspection and cleanup.
- Added fixture tests, CI, and an Arch Linux package.

The first release was verified on CachyOS with Niri, including the installed GTK app, read-only Polkit authorization, and the generated XDG Autostart unit. See the [README](README.md#verification-and-limitations) for the current test scope.
