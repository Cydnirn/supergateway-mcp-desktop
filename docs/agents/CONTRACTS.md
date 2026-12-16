# Contracts

Invariants a reviewer rejects a diff for. Each is checkable.

| # | Invariant | How a reviewer checks |
| --- | --- | --- |
| 1 | All systemd traffic goes through `src/systemd.rs` (`--user` scope only) | `grep -rn "systemctl\|org.freedesktop.systemd1" src/` returns only that file |
| 2 | Secrets never logged or in `Debug` | `grep -rn "derive(Debug" src/` shows no struct holding the PIN, or its Debug is manual |
| 3 | PIN read only on explicit action | The only `read_pin`/`secrets::` call site is a click handler |
| 4 | Every socket has a timeout | `grep -n "TcpStream::connect" src/` shows `connect_timeout` or a read/write timeout set |
| 5 | `~/mcp-gateway` opened read-only | No `File::create`, `OpenOptions::write`, or `fs::write` against that path |
| 6 | Start order is supergateway → oauth-front | `start_all` calls supergateway first; a comment states why |
| 7 | Health never claims truth from unit state alone | The health row renders port/HTTP result, not just `ActiveState` |

## Report block

When handing work over, state:

- What was verified by running it, with the command and its real output.
- What is believed but unverified, labelled as such.
- Any invariant above that the diff does not satisfy, and why.
