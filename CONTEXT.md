# What this is

A Linux desktop control panel for the MCP gateway that exposes this computer's
tools to Gemini on the web. It starts, stops and explains two systemd **user**
units, and shows why one failed without opening a terminal.

## Actors

| Actor | Cares about |
| --- | --- |
| The owner (single user, this workstation) | Did it start? Why did it fail? What do the logs say? |
| Gemini (remote MCP client) | Reaching `https://<host>/mcp` with a valid OAuth token |
| systemd (user manager) | Unit state, restarts, journal output |

## System boundary

This app is a **controller**, not the gateway. It owns:

- The two unit definitions (`src/units/`), copied to `~/.config/systemd/user/`.
- Reading unit state, streaming journal output, issuing start/stop/enable.

It does **not** own:

- `~/mcp-gateway` — Supergateway config, OAuth front, keys, the PIN. Read-only.
- The public ingress (`tailscale serve`). It reports its state; changing it is out
  of scope.
- Supergateway itself. It is a separate Node process the unit launches.

## Why it exists

The gateway is two processes behind one public URL. Debugging "Gemini says it
can't connect" means checking a unit state, a port, a health endpoint and a log —
four commands. The app puts those on one screen.

## Deviances from the obvious approach (settled, do not re-litigate)

| # | Decision | Why |
| --- | --- | --- |
| 1 | Stable Rust 1.100.1 pinned by version | gpui 0.3.0 requires Rust 1.100+ (`trim_prefix_suffix`), while `mise` exports 1.99.0 |
| 2 | D-Bus `PropertiesChanged` instead of polling | Instant state, and the signal carries the failure reason |
| 3 | PIN behind click-to-reveal + 30 s auto-hide | A shell-granting secret in a window is a shoulder-surfing target |
| 4 | No tray icon, no separate quit button | Titlebar X / Alt+F4 / Ctrl+C exit; a tray adds a dependency and a lifecycle |
| 5 | Health is port + `/healthz`, not process exit code | systemd says `active` for a process that answers nothing |

## Out of scope

- Editing `~/mcp-gateway/config/*` or `secrets/*`.
- `tailscale serve` / funnel management.
- Multi-machine, multi-user, remote hosts.
- Writing or rotating credentials.

## Stack

Rust 2024 edition on stable `1.100.1` (pinned in `rust-toolchain.toml`), gpui
0.3.0 (`gpui` + `gpui_platform` with windowing features on `gpui_platform`),
zbus 6 for systemd, Tokio for D-Bus/journal/health I/O, and timeout-bounded
HTTP/TCP `/healthz` probes.
