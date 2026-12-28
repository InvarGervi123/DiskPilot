# Project state

- DiskPilot 0.1.0 includes the GTK application, eight independent cleanup providers, the read-only JSON CLI, a Polkit helper, SQLite history, and Arch packaging.
- The installed app was exercised on CachyOS with Niri. The test covered read-only Polkit authorization and estimates, XDG Autostart dispatch, and single-instance behavior. Live privileged deletion was outside that test.
- Automated checks use isolated fixtures. The release workflow builds and checks the Arch package in an Arch CI environment. See the README for test scope and known limitations.
