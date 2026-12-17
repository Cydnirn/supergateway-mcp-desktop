# Workflow

## Intake

A request arrives as a behaviour change ("show the failure reason", "start both at
once"). Before code:

1. Say which of the four surfaces it touches: systemd state, health probe, secret
   display, or theme.
2. Check `docs/agents/CONTRACTS.md` — a change that breaks an invariant needs the
   invariant amended first, in the same diff.
3. A UI change needs a `cargo run` screenshot or a described manual check; there
   is no UI test harness here.

## Roles

Single developer, single reviewer. The reviewer's job is the contracts table, not
style.

## Gates

| Gate | Command | Proves |
| --- | --- | --- |
| Build | `cargo build` | the pinned nightly still compiles the tree |
| Lint | `cargo clippy --all-targets` | no warnings introduced |
| Test | `cargo test` | unit tests (health parsing, unit-name encoding) pass |
| Manual | `cargo run` | the window opens and reflects real unit state |

CI runs the Build, Lint and Test gates in `.github/workflows/ci.yml` on every
pull request and push to `main`, in a Fedora 44 container, with `--locked`
checks and `cargo clippy --locked --all-targets -- -D warnings` (warnings fail
CI). `.github/workflows/release.yml` re-runs the same gates on a pushed `vX.Y.Z`
tag (tag must equal `Cargo.toml` version and be reachable from `main`) before
packaging the tarball and Fedora RPM. The Manual gate stays local.

## Escalation

- A dependency that needs stable → stop, the toolchain pin is a decision, not a bug.
- A change that would write to `~/mcp-gateway` → stop, that path is read-only by contract.
- A workflow that needs the PIN without a user click → stop, that is invariant 3.
