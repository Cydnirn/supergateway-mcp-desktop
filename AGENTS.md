# AGENTS.md

Control panel for this machine's MCP gateway: Rust + gpui, drives two systemd
**user** units. Read `CONTEXT.md` for what and why.

## Build and run

`mise` exports `RUSTUP_TOOLCHAIN=1.99.0`, which outranks `rust-toolchain.toml`.
`gpui 0.3.0` needs stable Rust `1.100+` (`trim_prefix_suffix` was stabilized in
`1.100.0`), so `1.99.0` dies in `gpui-macros`. Select the pinned stable `1.100.1`
explicitly and put its `bin` first on `PATH` (clippy resolves `clippy-driver`
through `PATH`):

```bash
TB=~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" build --locked
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" run
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" clippy --locked --all-targets -- -D warnings
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" test --locked
```

If a build fails inside `gpui-macros` on a stable-only API, the pin was bypassed —
do not "fix" it by editing dependencies, restore the pin. Evidence in
`docs/agents/BUILD-NOTES.md`.

## Ownership

| Path | Owns |
| --- | --- |
| `src/units/` | The **canonical** `.service` files. Edits here, then copy to `~/.config/systemd/user/` |
| `~/mcp-gateway` | NOT ours. Read-only. Config, OAuth front, keys, PIN |
| `src/systemd.rs` | All D-Bus traffic. Nothing else talks to systemd |
| `src/health.rs` | All network probes. No other module opens a socket |

## Invariants a reviewer rejects a diff for

1. **No unit is started without the other being considered.** `oauth-front`
   without `supergateway` answers 502; `supergateway` without `oauth-front` is
   unreachable but harmless. Start order and this asymmetry are deliberate.
2. **Secrets are never logged, never in a panic message, never in a Debug derive.**
   The PIN lives in a type whose `Debug` is redacted.
3. **The PIN is only read on explicit user action**, never at startup, never for
   health, never polled.
4. **Health probes have a timeout.** A hung port must not hang the UI thread.
5. **systemd calls are `--user` scope.** Reaching for the system bus is a bug.
6. **Nothing under `~/mcp-gateway` is written.** Open files read-only.

## Gotchas paid for already

- gpui 0.3.0 needs stable Rust **1.100+** (`trim_prefix_suffix` stabilized in
  1.100.0); Rust 1.99.0 fails in `gpui-macros`.
- `cx.open_window(...)` returns a `Task`; call `.detach()` or the window closes.
- Use `gpui_platform::application()`, not `gpui::Application::new()`.
- `systemctl is-active` reports `active` for a process that answers nothing —
  probe the port, don't trust the unit state alone.
- `libxkbcommon-devel` and `libxkbcommon-x11-devel` are required to link; the runtime `.so`s being present is not enough.
- In gpui 0.3.0, `wayland` and `x11` on `gpui` are no-ops; enable `features = ["wayland", "x11"]` on `gpui_platform`, otherwise `gpui_platform_linux` silently builds headless and no window ever appears.
- `src/ui.rs` is reactive: tokio background tasks own the systemd watch and a
  `journalctl --user` child process; results flow over `tokio::sync` channels
  awaited directly in `cx.spawn` tasks, with on-demand timer tasks for the PIN
  countdown and copy feedback (no 200 ms polling loop). Neither spawns D-Bus
  calls outside `src/systemd.rs` — look there for bus traffic, in `src/ui.rs`
  for the process model. Appearance comes from `WindowAppearance` observed via
  `cx.observe_window_appearance` (no `gsettings` subprocess), and the log pane
  is a virtualized `gpui::list` backed by `gpui::ListState`.

## Plans

`docs/plans/` is canonical. Do not create a second plan directory.
