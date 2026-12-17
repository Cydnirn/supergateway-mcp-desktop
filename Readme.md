# supergateway-mcp-desktop

A Linux desktop control panel for managing this machine's local MCP gateway (`supergateway` + `oauth-front`), which exposes local tools to Gemini on the web. Built with Rust and [gpui](https://www.gpui.rs/) (`0.3.0`).

## Overview

Debugging why a remote MCP client cannot connect usually means checking a systemd unit state, a local port, a `/healthz` endpoint, and journal logs across two separate processes. `supergateway-mcp-desktop` brings those together into a single window without opening a terminal.

It manages two **systemd user units** (`--user` scope):

- **`supergateway.service`** — The Supergateway MCP server listening on `127.0.0.1:8080` (`/healthz`).
- **`oauth-front.service`** — The OAuth 2.1 front door listening on `127.0.0.1:8443` (`/healthz`), handling OAuth and PIN verification in front of Supergateway.

### Features

- **Real-time systemd status** via D-Bus `PropertiesChanged` signals (`zbus` 6) instead of polling, including unit failure reasons.
- **Paired unit control** to start, stop, and enable the user units while respecting their dependency order.
- **Live health probing** of `:8080/healthz`, `:8443/healthz`, and `tailscale serve status` (since `systemctl is-active` alone does not guarantee a process is answering requests).
- **Live log streaming** from `journalctl --user` for both units.
- **Protected PIN display** that reads the gateway PIN from `~/mcp-gateway` only on explicit user click and auto-hides after 30 seconds.

### System Boundary

This application is a **controller**, not the gateway itself:

- **Owned by this repo:** The desktop UI, systemd D-Bus control (`src/systemd.rs`), health probes (`src/health.rs`), and the canonical unit definitions in `src/units/`.
- **Not owned (read-only / out of scope):** `~/mcp-gateway` (Supergateway config, OAuth front, keys, and PIN), `tailscale serve` / funnel configuration, and the Node.js gateway processes themselves.

## Installation

### Install from a release (prebuilt)

Each pushed `vX.Y.Z` tag publishes a GitHub Release with:

- `supergateway-mcp-desktop-<version>-x86_64-linux-gnu.tar.gz` — release binary, `units/*.service`, desktop entry & icon, `README.md`, `LICENSE`
- `supergateway-mcp-desktop-<version>-<release>.x86_64.rpm` — installs `/usr/bin/supergateway-mcp-desktop`, desktop entry, and icon (the units are machine-specific and ship in the tarball)
- `SHA256SUMS` — checksums for both packages

Verify and install from the downloaded release assets:

```bash
sha256sum -c SHA256SUMS --ignore-missing

tar -xzf supergateway-mcp-desktop-<version>-x86_64-linux-gnu.tar.gz
install -Dm755 supergateway-mcp-desktop-<version>-x86_64-linux-gnu/supergateway-mcp-desktop ~/.local/bin/supergateway-mcp-desktop
install -Dm644 supergateway-mcp-desktop-<version>-x86_64-linux-gnu/supergateway-mcp-desktop.desktop ~/.local/share/applications/supergateway-mcp-desktop.desktop
install -Dm644 supergateway-mcp-desktop-<version>-x86_64-linux-gnu/supergateway-mcp-desktop.png ~/.local/share/icons/hicolor/512x512/apps/supergateway-mcp-desktop.png
# or, with the RPM:
sudo dnf install ./supergateway-mcp-desktop-<version>-*.x86_64.rpm
```

The tarball also contains `units/supergateway.service` and `units/oauth-front.service` for step 2 below. Building from source is only needed for development.

### Prerequisites

- **OS:** Linux with Wayland or X11 (the included `install.sh` targets Fedora via `dnf`).
- **Rust toolchain:** Stable `1.100.1` with `rustfmt` and `clippy` (pinned in `rust-toolchain.toml`). `gpui 0.3.0` needs Rust `1.100+` because `trim_prefix_suffix` was stabilized in `1.100.0`; `mise` on this machine may still export `1.99.0`, which cannot build it.
- **System libraries (Fedora):** `gcc`, `gcc-c++`, `pkgconf-pkg-config`, `libxkbcommon-devel`, `libxkbcommon-x11-devel`, `libxcb-devel`, `fontconfig-devel`, `freetype-devel`, `libwayland-client`, `vulkan-loader`, `mesa-vulkan-drivers`, `libglvnd-egl`, `libglvnd-gles`, `fontconfig`, `freetype`, `systemd`, `glib2`, `xdg-utils`.

### 1. Install dependencies and toolchain (Fedora)

Run the setup script as your normal user (`sudo` is invoked only for `dnf`):

```bash
./install.sh
```

This installs the required Fedora packages, installs `rustup` if missing, and installs the pinned stable toolchain (read from `rust-toolchain.toml`, defaulting to `1.100.1`).

### 2. Install the systemd user units

Copy the canonical unit files from `src/units/` into your user systemd directory and reload the user daemon:

```bash
mkdir -p ~/.config/systemd/user
cp src/units/supergateway.service src/units/oauth-front.service ~/.config/systemd/user/
systemctl --user daemon-reload
```

> **Note:** The unit files in `src/units/` expect your gateway installation at `~/mcp-gateway` and Node 24 installed via `mise` at `~/.local/share/mise/installs/node/24/bin/`.

### 3. Build and run

If `RUSTUP_TOOLCHAIN` is not overridden in your shell, you can build and run with Cargo directly (it reads `rust-toolchain.toml`):

```bash
cargo build --locked
cargo run
```

If your environment sets `RUSTUP_TOOLCHAIN` (for example `mise` exporting `1.99.0`), it overrides `rust-toolchain.toml` and `1.99.0` cannot build `gpui 0.3.0`. Select the pinned stable `1.100.1` toolchain explicitly instead:

```bash
TB=~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" build --locked
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" run
```

## Development

Run tests and Clippy using the pinned stable `1.100.1` toolchain:

```bash
TB=~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" test --locked
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" clippy --locked --all-targets -- -D warnings
```

### Project Structure

| Path | Purpose |
| --- | --- |
| `src/main.rs` | Application entry point, Tokio runtime lifecycle, and `gpui_platform` window initialization (`QuitMode::LastWindowClosed`) |
| `src/ui.rs` | Reactive `gpui` panel: `cx.spawn` tasks over `tokio::sync` channels/oneshot, live `WindowAppearance` observation, on-demand PIN/copy timers, and a virtualized `gpui::list` log pane |
| `src/theme.rs` | Light/dark palettes mapped from `WindowAppearance` via `Mode::from_appearance` (no `gsettings` subprocess) |
| `src/titlebar.rs`, `src/scrollbar.rs` | Client-side title strip with keyed drag state, and an overlay scrollbar supporting `ScrollHandle` and `ListState` |
| `src/systemd.rs` | All systemd `--user` D-Bus calls and `PropertiesChanged` stream (`zbus`) |
| `src/health.rs` | HTTP `/healthz` probes (`:8080`, `:8443`) and `tailscale serve status` check |
| `src/secrets.rs` | On-demand, read-only PIN loading with redacted `Debug` |
| `src/units/` | Canonical `supergateway.service` and `oauth-front.service` files |
| `install.sh` | Fedora dependency installer and pinned stable Rust toolchain installer (reads `channel` from `rust-toolchain.toml`) |
| `.github/workflows/ci.yml` | PR/main CI in a Fedora 44 container: build, clippy `-D warnings`, tests |
| `.github/workflows/release.yml` | `v*` tag release: gates, tarball + Fedora RPM + `SHA256SUMS` to GitHub Release |
| `packaging/supergateway-mcp-desktop.spec` | RPM spec for the prebuilt binary, desktop entry, and icon |
| `packaging/supergateway-mcp-desktop.desktop` | XDG desktop entry (`app_id`: `supergateway-mcp-desktop`) |
| `packaging/supergateway-mcp-desktop.png` | 512×512 application icon |
| `LICENSE` | MIT license |
| `CONTEXT.md` | Design context, system boundaries, and architectural decisions |
| `docs/agents/BUILD-NOTES.md` | Measured toolchain, `gpui 0.3.0`, and `zbus 6` notes |

## CI and Releases

- **CI** (`.github/workflows/ci.yml`) runs on pull requests and pushes to `main` inside a Fedora 44 container: installs the build dependencies and the pinned stable toolchain from `rust-toolchain.toml` (`1.100.1`), then runs `cargo build --locked`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`.
- **Release** (`.github/workflows/release.yml`) runs on pushed `v*` tags. It fails if the tag version differs from `version` in `Cargo.toml` or if the tagged commit is not reachable from `main`, re-runs the CI gates, builds the release binary, packages the tarball and Fedora RPM, and attaches them with `SHA256SUMS` to the GitHub Release.

Cutting a release:

1. Bump `version` in `Cargo.toml` and commit on `main`.
2. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.

## License

MIT
