#!/usr/bin/env bash
set -euo pipefail

stage=
if [[ ${1:-} == --stage && $# == 2 ]]; then
    stage=$(realpath -m -- "$2")
    [[ $stage != / ]] || { echo "Refusing to stage into /" >&2; exit 2; }
    elevate=()
elif [[ $# == 0 ]]; then
    if command -v pacman >/dev/null && pacman -Q diskpilot >/dev/null 2>&1; then
        echo "DiskPilot is package-managed. Remove it with sudo pacman -R diskpilot." >&2
        exit 2
    fi
    elevate=(sudo --)
else
    echo "Usage: ./uninstall.sh [--stage DESTDIR]" >&2
    exit 2
fi

app=io.github.diskpilot.DiskPilot
"${elevate[@]}" rm -f -- "${stage}/etc/xdg/autostart/$app.desktop" \
    "${stage}/usr/share/polkit-1/actions/$app.policy" \
    "${stage}/usr/bin/diskpilot" "${stage}/usr/lib/diskpilot/diskpilot-helper" \
    "${stage}/usr/share/applications/$app.desktop" \
    "${stage}/usr/share/icons/hicolor/128x128/apps/$app.png" \
    "${stage}/usr/share/metainfo/$app.metainfo.xml" \
    "${stage}/usr/share/licenses/diskpilot/LICENSE" \
    "${stage}/usr/share/licenses/diskpilot/GPL-3.0-only.txt" \
    "${stage}/usr/share/licenses/diskpilot/NOTICE"
