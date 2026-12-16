# Plan — supergateway-mcp-desktop

Locked after a three-round interview. Re-confirm anything found broken during build.

## Goal

A Linux desktop control panel (Rust/gpui) for the two systemd **user** units behind
this machine's MCP gateway, so starting/stopping them and seeing why they failed
doesn't require a terminal.

## Decisions (settled)

| # | Decision | Choice |
|---|---|---|
| 1 | Behaviour | Toggle + status + live logs, both units in one window |
| 2 | Scope | `systemctl --user` (no polkit prompt, login-scoped) |
| 3 | Unit ownership | App bundles the two unit files as source of truth; config stays in `~/mcp-gateway` |
| 4 | UI | gpui directly, no component framework |
| 5 | Secrets | PIN shown behind click-to-reveal, auto-hides after 30s |
| 6 | Toolchain | Pin nightly via `rust-toolchain.toml` (stable 1.99.0 cannot build gpui 0.3.0) |
| 7 | Status source | D-Bus `PropertiesChanged` on `org.freedesktop.systemd1`, not polling |
| 8 | Health | Per-unit port + `/healthz` + public URL state |
| 9 | ADE | Self-contained scaffold, no skill symlink |
| 10 | Exit | Ctrl+C, no tray |
| 11 | Theme | Follow system appearance, dark default |

## Measured facts this plan rests on

- gpui 0.3.0 fails on stable 1.99.0: `gpui-macros` uses unstable `trim_prefix_suffix`.
  Builds clean on nightly 1.102.0, ~90 s cold.
- `org.freedesktop.systemd1` is on the session bus; `ActiveState`/`SubState` are
  `emits-change`.
- `gsettings get org.gnome.desktop.interface color-scheme` → `prefer-dark`.
- Units are `~/.config/systemd/user/{supergateway,oauth-front}.service`, already
  enabled; `supergateway` reads `EnvironmentFile=~/mcp-gateway/secrets/env`.
- Health endpoints already exist: `:8080/healthz` (gateway), `:8443/healthz` (front).
- `libxkbcommon-devel` headers are **absent**; runtime `.so.0` present. Build may
  need `dnf install libxkbcommon-devel`.

## Layout

```text
supergateway-mcp-desktop/
  Cargo.toml
  rust-toolchain.toml        nightly pinned
  src/main.rs                bootstrap, window
  src/ui.rs                  view + controls
  src/systemd.rs             zbus: state, signals, start/stop/enable
  src/health.rs              port + HTTP probe + public URL
  src/units/                 bundled .service copies (source of truth)
  src/secrets.rs             PIN read + reveal timer
  src/theme.rs               light/dark from gsettings, dark default
  AGENTS.md  CONTEXT.md  docs/  (ADE layer)
```

## Risks accepted

- Nightly churn can break the build; `rust-toolchain.toml` pins a date, upgrade is manual.
- dconf/gsettings read is GNOME-shaped; on other desktops it falls back to dark.
- The PIN is readable by anything running as this user — the reveal step reduces
  exposure, it does not make the file private.
