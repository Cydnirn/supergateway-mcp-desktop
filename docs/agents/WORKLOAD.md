# Workload

Task board. Empty but shaped — one row per unit of work.

| # | Task | Surface | State | Notes |
| --- | --- | --- | --- | --- |
| 1 | Scaffold ADE layer | docs | done | AGENTS/CONTEXT/docs/agents |
| 2 | `rust-toolchain.toml` + Cargo manifest | build | done | nightly pinned |
| 3 | `src/units/` canonical unit files | systemd | done | copies of the live units |
| 4 | `src/systemd.rs` — state + signals + verbs | systemd | doing | MVP; 2026-12-16 hardening pass |
| 5 | `src/health.rs` — port + /healthz + public URL | health | doing | MVP; 2026-12-16 hardening pass |
| 6 | `src/secrets.rs` — PIN reveal + 30 s hide | secrets | doing | MVP; 2026-12-16 UX pass |
| 7 | `src/theme.rs` — gsettings light/dark | theme | doing | MVP; 2026-12-16 UX pass |
| 8 | `src/ui.rs` + `main.rs` — window | ui | doing | MVP; 2026-12-16 UX pass |
| 9 | Verify against live units | all | todo | `cargo run`, real state |

Tasks 4–8 were implemented in the initial MVP and are `doing` while they undergo
the 2026-12-16 hardening & UX polish pass
(`docs/plans/2026-12-16-hardening-and-ux-polish.md`).

States: `todo`, `doing`, `blocked`, `done`.
