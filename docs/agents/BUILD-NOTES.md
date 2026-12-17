# Build notes — measured, not assumed

Facts that cost time to discover while building this app. `AGENTS.md` carries the
short form; this file carries the evidence.

## The toolchain trap (important)

`rust-toolchain.toml` pins stable `1.100.1`, but **it has no effect on this
machine when mise is active**. mise exports `RUSTUP_TOOLCHAIN=1.99.0` in every
shell, and that environment variable outranks the toolchain file. Plain `cargo
build` therefore runs stable 1.99.0 and dies:

```
error[E0658]: use of unstable library feature `trim_prefix_suffix`
   --> gpui-macros-0.3.0/src/derive_inspector_reflection.rs:169:29
```

`trim_prefix_suffix` was stabilized in Rust **1.100.0**, so `gpui 0.3.0`
(including `gpui-macros 0.3.0`) builds on stable `1.100.1`; no nightly is
needed. Installed with:

```bash
env -u RUSTUP_TOOLCHAIN "$HOME/.cargo/bin/rustup" toolchain install 1.100.1 \
  --profile minimal --component rustfmt --component clippy
```

Confirmed by measuring:

| Invocation | `cargo --version` | Builds gpui? |
| --- | --- | --- |
| `cargo` (mise shim) | 1.99.0 | no (`trim_prefix_suffix` unstable) |
| `env -u RUSTUP_TOOLCHAIN cargo` | 1.99.0 | no |
| `env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo"` (`TB` = 1.100.1) | 1.100.1 | yes |
| `RUSTUP_TOOLCHAIN=<date-pinned-nightly> ~/.cargo/bin/cargo` (historical) | 1.102.0-nightly | yes |

`~/.cargo/bin/cargo` is the rustup proxy and does honour the variable; the mise
shim at `/usr/bin/mise` on `PATH` does not. The date-pinned nightly was the
original workaround before `trim_prefix_suffix` reached stable; stable `1.100.1`
supersedes it.

**Clippy needs one extra step.** `cargo clippy` resolves `clippy-driver` through
`PATH`, where the mise shim pins stable 1.99.0. Selecting the toolchain is not
enough — the toolchain's `bin` must come first in `PATH`:

```bash
TB=~/.rustup/toolchains/1.100.1-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" clippy --locked --all-targets -- -D warnings
```

## gpui 0.3.0 API notes

- Enter through `gpui_platform::application()`, not `gpui::Application::new()`,
  and set `.with_quit_mode(QuitMode::LastWindowClosed)`. On Linux `run()` returns
  when the event loop exits, so the Tokio runtime can stay owned on `main()`'s
  stack and be shut down with `rt.shutdown_timeout(500ms)` afterwards.
- **Windowing features live on `gpui_platform`, not `gpui`:** in 0.3.0 `gpui`'s
  `wayland`/`x11` features are no-ops, `gpui`'s `font-kit` feature is an empty
  no-op, and `gpui_platform`'s default `multithreaded` feature only targets wasm.
  The dependencies use `default-features = false`, with
  `features = ["wayland", "x11"]` on `gpui_platform`; without that the binary
  compiles and runs in headless mode (~12 MB RSS) and never opens a window.
  Linking requires both `libxkbcommon-devel` and `libxkbcommon-x11-devel`.
- `cx.open_window(...)` returns a `Task`; call `.detach()` or the window dies.
- The window builder closure is `'static`, so it must own any runtime handle it
  captures — a borrow fails with E0373.
- `cx.new(...)` needs `AppContext` in scope.
- `window.appearance()` reports light/dark; `cx.observe_window_appearance(window,
  ...)` tracks live changes. Theme selection uses `Mode::from_appearance`, with
  no `gsettings` subprocess.
- `window.use_keyed_state(key, cx, |_, _| ...)` returns an `Entity<T>` that
  persists across frames while the element renders. Use it for interaction state
  (`scrollbar::Drag`, `titlebar` drag-armed) — a fresh `Rc<Cell<_>>` per render
  is wiped by `window.refresh()` on mouse down/move. Update keyed state in canvas
  prepaint with `entity.update(cx, |state, _| ...)` and do not call `cx.notify()`
  there (that would loop renders).
- `gpui::list(ListState, ...)` virtualizes long panes; `ListState::new(count,
  ListAlignment::Top, overdraw)` with `set_follow_mode(FollowMode::Tail)` tails
  new entries, `splice`/`reset` keep the item count in sync, and
  `set_scroll_handler` reports follow changes. The overlay scrollbar abstracts
  `ScrollHandle` and `ListState` behind `ScrollTarget` (`offset_y`,
  `max_offset_y`, `set_offset_y`).
- `overflow_y_scroll` and `track_scroll` live on `StatefulInteractiveElement`,
  not `Div`. Chain `.id(...)` first to promote the element.
- `Entity::update_in` needs a `VisualContext`; there is no `update_in_any` in
  0.3.0. Prefer driving the UI reactively: background Tokio tasks send snapshots
  and logs over `tokio::sync::mpsc::unbounded_channel`, verbs complete over
  `tokio::sync::oneshot`, and foreground `cx.spawn(async move |this, cx| ...)`
  tasks await them directly and call `cx.notify()`. No 200 ms polling loop.
- On-demand timers use `cx.background_executor().timer(duration).await` inside a
  stored `gpui::Task<()>`: the PIN countdown ticks once per second only while
  revealed, and the copy confirmation expires after 2 s. The PIN load uses
  `cx.background_spawn` from the click handler only.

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
| `cargo build --locked` (stable `1.100.1`) | clean |
| `cargo clippy --locked --all-targets -- -D warnings` (stable `1.100.1`) | no warnings |
| `cargo test --locked` (stable `1.100.1`) | 36 passed |
| `CONTRACTS.md` grep checks | all 7 invariants hold (`org.freedesktop.systemd1` only in `src/systemd.rs`; `Pin::load` only in `src/secrets.rs` and the `reload_pin` click handler; no `File::create`/`OpenOptions`/`fs::write`) |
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
