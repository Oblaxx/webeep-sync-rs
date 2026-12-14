#!/usr/bin/env bash
# Builds the Linux binary and .deb / .rpm packages.
#
# Build dependencies (Debian/Ubuntu):
#   sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev \
#        libayatana-appindicator3-dev libxdo-dev libdbus-1-dev libfontconfig-dev libxkbcommon-dev
# Fedora:
#   sudo dnf install gtk3-devel webkit2gtk4.1-devel libayatana-appindicator-gtk3-devel \
#        libxdo-devel dbus-devel fontconfig-devel libxkbcommon-devel
# Packagers: cargo install cargo-deb cargo-generate-rpm
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
cargo build --release -p webeep-sync
mkdir -p target/linux
if command -v cargo-deb >/dev/null; then
  cargo deb -p webeep-sync --no-build --output target/linux/webeep-sync-debian.deb
fi
if command -v cargo-generate-rpm >/dev/null; then
  cargo generate-rpm -p crates/webeep-sync --output target/linux/webeep-sync-redhat.rpm
fi
ls -la target/linux target/release/webeep-sync
