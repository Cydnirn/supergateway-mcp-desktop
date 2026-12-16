# Plan — Hardening, Contract Compliance, Docs Sync & UX Polish

Locked after `/grill-me` interview on 2026-12-16. Extends the canonical
[2026-12-14-desktop-control-panel.md](./2026-12-14-desktop-control-panel.md) plan.

## Agreed Scope & Decisions

1. **Scope**: Bugfixes + contract compliance + docs/repo hygiene + essential UX polish.
2. **Invariant 1 (paired units)**:
   - Starting `oauth-front.service` when `supergateway.service` is not running automatically starts `supergateway.service` first (aborting if `supergateway` fails) and reports the paired action.
   - Stopping `supergateway.service` while `oauth-front.service` is running proceeds, returning an explicit warning (`"supergateway stopped — oauth-front will answer 502"`).
   - Starting `supergateway` alone or stopping `oauth-front` alone proceeds cleanly.
3. **Health & Systemd Diagnostics**:
   - Async background refresh every **5 seconds** plus immediate refresh on D-Bus `PropertiesChanged` or verb completion. Nothing blocks the GPUI UI thread.
   - `src/systemd.rs` queries both `org.freedesktop.systemd1.Unit` (`ActiveState`, `SubState`, `UnitFileState`) and `org.freedesktop.systemd1.Service` (`ExecMainStatus`, `Result`) so failed units show real exit codes and systemd failure reasons.
   - `src/health.rs` adds an async `public_ingress_async()` running `tailscale serve status` via `tokio::process::Command` with `kill_on_drop(true)` and a **2 s timeout**; keeps HTTP 200 `/healthz` checks with 1.5 s socket timeouts.
4. **UI & Log Pane Polish**:
   - Unique GPUI button element IDs (`btn-{scope}-{label}`), visual disabled/busy state while verbs run asynchronously.
   - Verb outcomes/warnings preserved in `status_note` (not overwritten by background refreshes).
   - PIN countdown ticks smoothly once per second while revealed.
   - Per-unit `journalctl --user` streams with `kill_on_drop(true)`, unit prefixes, filter tabs (`All` / `supergateway` / `oauth-front`), `Follow` toggle, and `Clear` button.
5. **Docs & Repo Hygiene**:
   - Update `AGENTS.md` with the working PATH-prefixed nightly toolchain commands from `docs/agents/BUILD-NOTES.md` and document the channel-driven UI / `journalctl` process model (closing `docs/ade/audit-2026-12-14.md` findings #1 and #2).
   - Sync `docs/agents/WORKLOAD.md` and `docs/ade/audit-2026-12-14.md`.
   - Remove empty `src/systemd/` directory and stale `#[allow(dead_code)]` on `Palette` in `src/theme.rs`.
   - Commit `orca.yaml`.
6. **Live Verification (Workload #9)**:
   - Non-disruptive live verification: `cargo test`, `cargo clippy --all-targets`, `cargo build`, `CONTRACTS.md` grep checks, and launching the GUI window against live units without stopping/restarting live services.

## Orchestration Waves (OpenCode Agents in Isolated Git Worktrees)

| Wave | Agent | Owned Files | Goal |
| --- | --- | --- | --- |
| 1 (parallel) | `backend-hardening` | `src/systemd.rs`, `src/health.rs` | Query `Service` interface (`ExecMainStatus`, `Result`); add Invariant-1-safe unit helpers (`start_unit_safe`, `stop_unit_safe`, `toggle_unit_safe`, `restart_all`); add async/timeout `public_ingress_async` & async probe wrappers; expand unit tests. |
| 1 (parallel) | `docs-hygiene` | `AGENTS.md`, `docs/agents/WORKLOAD.md`, `docs/ade/audit-2026-12-14.md`, `src/theme.rs`, `src/systemd/` | Fix `AGENTS.md` build gate + UI/journalctl gotcha; update audit & workload status; remove empty `src/systemd/` dir and stale `#[allow(dead_code)]`. |
| 2 (after Wave 1 merge) | `ui-overhaul` | `src/ui.rs`, `src/main.rs` | Fully async snapshot & verb architecture (no UI-thread blocking); 5 s periodic health refresh; preserve verb errors/warnings; unique button IDs + busy state; 1 s PIN countdown tick; filtered/followable/clearable per-unit `journalctl` pane with `kill_on_drop(true)`. |
| 3 (coordinator) | Main agent | All + `docs/agents/WORKLOAD.md`, `docs/agents/BUILD-NOTES.md` | Merge Wave 2, run all gates & `CONTRACTS.md` checks, perform non-disruptive live GUI verification, record verified evidence, commit final state. |

## Build & Gate Command (Mandatory on this Machine)

```bash
TB=~/.rustup/toolchains/nightly-2026-12-14-x86_64-unknown-linux-gnu/bin
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" test
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" clippy --all-targets
env -u RUSTUP_TOOLCHAIN PATH="$TB:$PATH" "$TB/cargo" build
```
