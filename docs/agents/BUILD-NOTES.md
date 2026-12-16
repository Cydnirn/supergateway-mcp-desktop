# Build notes — measured, not assumed

Facts that cost time to discover while building this app. `AGENTS.md` carries the
short form; this file carries the evidence.

## The toolchain trap (important)

`rust-toolchain.toml` pins `nightly-2026-12-14`, but **it has no effect on this
machine**. mise exports `RUSTUP_TOOLCHAIN=1.99.0` in every shell, and that
environment variable outranks the toolchain file. Plain `cargo build` therefore
runs stable 1.99.0 and dies:

```
error[E0658]: use of unstable library feature `trim_prefix_suffix`
   --> gpui-macros-0.3.0/src/derive_inspector_reflection.rs:169:29
```

Confirmed by measuring both:

| Invocation | `cargo --version` | Builds gpui? |
| --- | --- | --- |
| `cargo` (mise shim) | 1.99.0 | no |
| `env -u RUSTUP_TOOLCHAIN cargo` | 1.99.0 | no |
| `RUSTUP_TOOLCHAIN=nightly-2026-12-14 ~/.cargo/bin/cargo` | 1.102.0-nightly | yes |

`~/.cargo/bin/cargo` is the rustup proxy and does honour the variable; the mise
shim at `/usr/bin/mise` on `PATH` does not.

**Clippy needs one extra step.** `cargo clippy` resolves `clippy-driver` through
`PATH`, where the mise shim pins stable. Selecting the toolchain is not enough —
the toolchain's `bin` must come first in `PATH`:

```bash
TB=~/.rustup/toolchains/nightly-2026-12-14-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" clippy --all-targets
```

Nightly dates are not continuous: `nightly-2026-12-15` does not exist yet, and
`nightly-2026-12-13` is one commit too old (it lacks the stabilised API).

## gpui 0.3.0 API notes

- Enter through `gpui_platform::application()`, not `gpui::Application::new()`.
- **Windowing features live on `gpui_platform`, not `gpui`:** in 0.3.0 `gpui`'s
  `wayland`/`x11` features are no-ops, and `gpui_platform` disables
  `gpui_platform_linux`'s defaults. Putting `features = ["wayland", "x11"]` on
  `gpui_platform` is required; without it the binary compiles and runs in headless
  mode (~12 MB RSS) and never opens a window. Linking requires both
  `libxkbcommon-devel` and `libxkbcommon-x11-devel`.
- `cx.open_window(...)` returns a `Task`; call `.detach()` or the window dies.
- The window builder closure is `'static`, so it must own any runtime handle it
  captures — a borrow fails with E0373.
- `cx.new(...)` needs `AppContext` in scope.
- `overflow_y_scroll` and `track_scroll` live on `StatefulInteractiveElement`,
  not `Div`. Chain `.id(...)` first to promote the element.
- `Entity::update_in` needs a `VisualContext`; there is no `update_in_any` in
  0.3.0. Drive the UI through a channel and `cx.notify()` instead of updating the
  entity from a background task.

## zbus 6 API notes

- `MatchRule::builder()` setters are infallible (they record errors); only
  `build()` returns `Result`.
- `MessageStream::for_match_rule(rule, &conn, None)` — there is no `.filter()`
  combinator on the stream.
- `Message` has `header()`, not `path()`; use `msg.header().path()`.
- Deprecated aliases: use `zbus::OwnedObjectPath` and
  `zbus::zvariant::OwnedVariant`.
- The session bus is at `unix:path=/run/user/1000/bus`; a process started outside
  a login session must set `DBUS_SESSION_BUS_ADDRESS` or the connect fails
  silently and the UI shows `unknown`.

## Verified behaviour

| Check | Result |
| --- | --- |
| `cargo build` (pinned) | clean |
| `cargo clippy --all-targets` (pinned, PATH-prefixed) | no warnings |
| `cargo test` | 23 passed |
| `CONTRACTS.md` grep checks | all 7 invariants hold (`org.freedesktop.systemd1` only in `src/systemd.rs`) |
| Window opens on Wayland | real Wayland + WGPU window (~156 MB RSS, zero stderr, clean exit with no orphan children) |
| Journal streams | two per-unit `journalctl --user -u <unit> -f -n 120 -o cat --no-pager` children attached (`kill_on_drop(true)`) |
| Unit state read | D-Bus `Unit` + `Service` interfaces: `active/running/enabled`, `Result=success`, `ExecMainStatus=0` |
| Health endpoints | `:8080/healthz` -> 200 `ok`, `:8443/healthz` -> 200 `{"ok":true}`, `tailscale serve status` -> `No serve config` |
| Live update signal | `PropertiesChanged` observed on `oauth_2dfront_2eservice` for `ActiveState`/`SubState` (2026-12-14) |
| Survives a unit restart | window stayed up while `oauth-front` was restarted (2026-12-14) |

**Not verified:** the rendered pixels. This session has no screen-capture path
(X authorisation is denied to the agent, and the portal call needs a desktop
session token), so the layout is confirmed only by "a window exists and does not
crash". Treat visual polish as unreviewed.
