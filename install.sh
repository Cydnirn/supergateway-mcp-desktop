#!/usr/bin/env bash
# Install build and runtime dependencies for supergateway-mcp-desktop on Fedora.
set -euo pipefail

if [[ "$(id -u)" -eq 0 ]]; then
  echo "Run as your normal user; sudo is used for dnf only." >&2
  exit 1
fi

if [[ ! -r /etc/os-release ]]; then
  echo "Cannot detect the operating system (/etc/os-release missing)." >&2
  exit 1
fi

# shellcheck disable=SC1091
source /etc/os-release
if [[ "${ID:-}" != "fedora" ]]; then
  echo "This script targets Fedora (found: ${PRETTY_NAME:-unknown})." >&2
  exit 1
fi

sudo dnf install -y \
  gcc gcc-c++ pkgconf-pkg-config \
  libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel \
  fontconfig-devel freetype-devel \
  libwayland-client vulkan-loader mesa-vulkan-drivers \
  libglvnd-egl libglvnd-gles fontconfig freetype \
  systemd glib2 xdg-utils

if [[ ! -x "$HOME/.cargo/bin/rustup" ]] && ! command -v rustup >/dev/null 2>&1; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
    sh -s -- -y --profile minimal --no-modify-path
fi

RUSTUP="$HOME/.cargo/bin/rustup"
[[ -x "$RUSTUP" ]] || RUSTUP="$(command -v rustup)"

# Match rust-toolchain.toml; fall back to the current stable pin when run
# outside the repository root.
channel="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml 2>/dev/null || true)"
channel="${channel:-1.100.1}"

"$RUSTUP" toolchain install "$channel" \
  --profile minimal --component rustfmt --component clippy

if [[ -n "${RUSTUP_TOOLCHAIN:-}" ]]; then
  echo "Note: RUSTUP_TOOLCHAIN=$RUSTUP_TOOLCHAIN (e.g. mise 1.99.0) overrides rust-toolchain.toml." >&2
  echo "Build with: env -u RUSTUP_TOOLCHAIN PATH=\"\$HOME/.rustup/toolchains/$channel-x86_64-unknown-linux-gnu/bin:\$PATH\" \"\$HOME/.rustup/toolchains/$channel-x86_64-unknown-linux-gnu/bin/cargo\" build --locked" >&2
else
  echo "Dependencies installed. Build with: cargo build --locked"
fi
