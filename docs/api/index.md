# API index

This app consumes two local APIs. It exposes none.

| Surface | Protocol | Where |
| --- | --- | --- |
| systemd user manager | D-Bus `org.freedesktop.systemd1` | session bus |
| Gateway health | HTTP GET `/healthz` | `127.0.0.1:8080`, `127.0.0.1:8443` |

## systemd

| What | Path / member |
| --- | --- |
| Start a unit | `Manager.StartUnit(name, "replace")` |
| Stop a unit | `Manager.StopUnit(name, "replace")` |
| Restart | `Manager.RestartUnit(name, "replace")` |
| Enable | `Manager.EnableUnitFiles([name], false, false)` |
| Read state | `org.freedesktop.DBus.Properties.Get(Unit, "ActiveState" \| "SubState")` |
| Change signal | `PropertiesChanged` on `org.freedesktop.systemd1.Unit` |

Unit object path encoding: `.` → `_2e`, `-` → `_2d`, prefixed
`/org/freedesktop/systemd1/unit/`. So `oauth-front.service` is
`…/unit/oauth_2dfront_2eservice`.

## Health

| Endpoint | Returns |
| --- | --- |
| `http://127.0.0.1:8080/healthz` | `ok` when the gateway is up |
| `http://127.0.0.1:8443/healthz` | `{"ok":true}` from the OAuth front |

Both are loopback-only by design. There is no auth on them.
