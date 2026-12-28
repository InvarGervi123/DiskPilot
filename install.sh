#!/usr/bin/env bash
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
stage=
if [[ ${1:-} == --stage && $# == 3 ]]; then
    stage=$(realpath -m -- "$2")
    [[ $stage != / ]] || { echo "Refusing to stage into /" >&2; exit 2; }
    binaries=$(realpath -m -- "$3")
    elevate=()
elif [[ $# == 0 ]]; then
    [[ $EUID != 0 ]] || { echo "Run this script as your regular user" >&2; exit 2; }
    cd -- "$repo"
    cargo build --locked --release --target-dir "$repo/target"
    binaries=$repo/target/release
    elevate=(sudo --)
else
    echo "Usage: ./install.sh [--stage DESTDIR BIN_DIR]" >&2
    exit 2
fi

app=io.github.diskpilot.DiskPilot
for binary in diskpilot diskpilot-helper; do
    [[ -x $binaries/$binary ]] || { echo "Missing binary: $binaries/$binary" >&2; exit 1; }
done

"${elevate[@]}" install -Dm755 -- "$binaries/diskpilot" "${stage}/usr/bin/diskpilot"
"${elevate[@]}" install -Dm755 -- "$binaries/diskpilot-helper" "${stage}/usr/lib/diskpilot/diskpilot-helper"
"${elevate[@]}" install -Dm644 -- "$repo/packaging/$app.desktop" "${stage}/usr/share/applications/$app.desktop"
"${elevate[@]}" install -Dm644 -- "$repo/packaging/autostart.desktop" "${stage}/etc/xdg/autostart/$app.desktop"
"${elevate[@]}" install -Dm644 -- "$repo/packaging/$app.policy" "${stage}/usr/share/polkit-1/actions/$app.policy"
"${elevate[@]}" install -Dm644 -- "$repo/packaging/$app.png" "${stage}/usr/share/icons/hicolor/128x128/apps/$app.png"
"${elevate[@]}" install -Dm644 -- "$repo/packaging/$app.metainfo.xml" "${stage}/usr/share/metainfo/$app.metainfo.xml"
"${elevate[@]}" install -Dm644 -- "$repo/LICENSE" "${stage}/usr/share/licenses/diskpilot/LICENSE"
"${elevate[@]}" install -Dm644 -- "$repo/licenses/GPL-3.0-only.txt" "${stage}/usr/share/licenses/diskpilot/GPL-3.0-only.txt"
"${elevate[@]}" install -Dm644 -- "$repo/NOTICE" "${stage}/usr/share/licenses/diskpilot/NOTICE"
