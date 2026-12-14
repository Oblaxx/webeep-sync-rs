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

# Preflight dependency checks
if ! command -v cargo >/dev/null 2>&1; then
  echo "Error: Rust toolchain (cargo) not found (Rust >= 1.89 required)." >&2
  echo "Install with: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh" >&2
  exit 1
fi

missing_sys=0
if ! command -v cc >/dev/null 2>&1 || ! command -v pkg-config >/dev/null 2>&1; then
  missing_sys=1
else
  for lib in gtk+-3.0 webkit2gtk-4.1 ayatana-appindicator3-0.1 dbus-1 fontconfig xkbcommon; do
    if ! pkg-config --exists "$lib"; then
      echo "Missing system library: $lib" >&2
      missing_sys=1
    fi
  done
  if ! printf '#include <xdo.h>\n' | cc -E - >/dev/null 2>&1; then
    echo "Missing system header: xdo.h (libxdo)" >&2
    missing_sys=1
  fi
fi

if [[ $missing_sys == 1 ]]; then
  cat >&2 <<'EOF'
Error: Missing required Linux build dependencies.
Install them with:
  Debian/Ubuntu:
    sudo apt-get update && sudo apt-get install -y build-essential pkg-config \
      libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev \
      libxdo-dev libdbus-1-dev libfontconfig-dev libxkbcommon-dev
  Fedora:
    sudo dnf install -y gcc pkg-config gtk3-devel webkit2gtk4.1-devel \
      libayatana-appindicator-gtk3-devel libxdo-devel dbus-devel \
      fontconfig-devel libxkbcommon-devel
EOF
  exit 1
fi

cargo build --release -p webeep-sync
mkdir -p target/linux
if command -v cargo-deb >/dev/null; then
  cargo deb -p webeep-sync --no-build --output target/linux/webeep-sync-debian.deb
else
  echo "Note: cargo-deb not found, skipping .deb package (install with: cargo install cargo-deb --locked)" >&2
fi
if command -v cargo-generate-rpm >/dev/null; then
  cargo generate-rpm -p crates/webeep-sync --output target/linux/webeep-sync-redhat.rpm
else
  echo "Note: cargo-generate-rpm not found, skipping .rpm package (install with: cargo install cargo-generate-rpm --locked)" >&2
fi
tar -czf target/linux/webeep-sync-linux-x86_64.tar.gz -C target/release webeep-sync -C "$ROOT" LICENSE
ls -la target/linux target/release/webeep-sync
