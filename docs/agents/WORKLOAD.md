# Workload

Task board. Empty but shaped — one row per unit of work.

| # | Task | Surface | State | Notes |
| --- | --- | --- | --- | --- |
| 1 | Scaffold ADE layer | docs | done | AGENTS/CONTEXT/docs/agents |
| 2 | `rust-toolchain.toml` + Cargo manifest | build | done | nightly pinned |
| 3 | `src/units/` canonical unit files | systemd | done | copies of the live units |
| 4 | `src/systemd.rs` — state + signals + verbs | systemd | done | zbus 6, Service `ExecMainStatus`/`Result`, paired-unit helpers |
| 5 | `src/health.rs` — port + /healthz + public URL | health | done | timeouts + async probes + 2 s `tailscale` timeout |
| 6 | `src/secrets.rs` — PIN reveal + 30 s hide | secrets | done | redacted Debug + 1 s countdown tick |
| 7 | `src/theme.rs` — gsettings light/dark | theme | done | dark default, stale `allow(dead_code)` removed |
| 8 | `src/ui.rs` + `main.rs` — window | ui | done | async snapshot/verbs, 5 s probe, unique IDs, filtered log pane |
| 9 | Verify against live units | all | done | 23 tests, clippy 0 warnings, non-disruptive live launch verified |

All tasks completed through the 2026-12-16 hardening & UX polish pass
(`docs/plans/2026-12-16-hardening-and-ux-polish.md`). Visual pixel layout remains
manual-review only (see `docs/agents/BUILD-NOTES.md`).

States: `todo`, `doing`, `blocked`, `done`.
