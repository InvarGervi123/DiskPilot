#!/usr/bin/env bash
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd -- "$repo"
version=$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
archive=${1:-"$repo/packaging/arch/diskpilot-$version.tar.gz"}
LC_ALL=C tar --sort=name --format=gnu --mtime=@0 --owner=0 --group=0 --numeric-owner \
    --exclude=packaging/arch --transform "s,^,diskpilot-$version/," -cf - \
    Cargo.toml Cargo.lock LICENSE NOTICE README.md SECURITY.md CONTRIBUTING.md CHANGELOG.md docs licenses packaging src tests \
    install.sh uninstall.sh scripts .github | gzip -n > "$archive"
sha256sum -- "$archive"
