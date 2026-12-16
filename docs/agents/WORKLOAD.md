# Workload

Task board. Empty but shaped — one row per unit of work.

| # | Task | Surface | State | Notes |
| --- | --- | --- | --- | --- |
| 1 | Scaffold ADE layer | docs | done | AGENTS/CONTEXT/docs/agents |
| 2 | `rust-toolchain.toml` + Cargo manifest | build | done | nightly pinned |
| 3 | `src/units/` canonical unit files | systemd | done | copies of the live units |
| 4 | `src/systemd.rs` — state + signals + verbs | systemd | todo | zbus 6 |
| 5 | `src/health.rs` — port + /healthz + public URL | health | todo | timeouts |
| 6 | `src/secrets.rs` — PIN reveal + 30 s hide | secrets | todo | redacted Debug |
| 7 | `src/theme.rs` — gsettings light/dark | theme | todo | dark default |
| 8 | `src/ui.rs` + `main.rs` — window | ui | todo | two unit rows, log pane |
| 9 | Verify against live units | all | todo | `cargo run`, real state |

States: `todo`, `doing`, `blocked`, `done`.
