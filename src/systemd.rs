//! systemd **user** manager access. Every systemd call in this program goes
//! through this module (CONTRACTS invariant 1); nothing else opens the bus.
//!
//! Design notes that cost time to learn:
//! - `PropertiesChanged` on `org.freedesktop.systemd1.Unit` is the instant state
//!   source, so the UI never polls for unit state.
//! - Unit object paths encode `.` as `_2e` and `-` as `_2d`.
//! - `ActiveState == "active"` does not mean the service works. Health is
//!   `health::probe`, not this module.

use std::collections::HashMap;

use zbus::proxy;
use zbus::OwnedObjectPath;

pub const SUPER: &str = "supergateway.service";
pub const FRONT: &str = "oauth-front.service";

/// A unit's state as systemd reports it.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct UnitState {
    pub active: String,
    pub sub: String,
    pub enabled: bool,
    /// `ExecMainStatus` — the exit code of the last run, when the unit failed.
    pub exit_status: i32,
}

impl UnitState {
    pub fn running(&self) -> bool {
        self.active == "active"
    }
    pub fn failed(&self) -> bool {
        self.active == "failed"
    }
    /// One line a human can act on.
    pub fn headline(&self) -> String {
        match self.active.as_str() {
            "active" => "running".to_string(),
            "failed" => format!("failed (exit {})", self.exit_status),
            "activating" => "starting".to_string(),
            "deactivating" => "stopping".to_string(),
            "inactive" => "stopped".to_string(),
            "" => "unknown".to_string(),
            other => other.to_string(),
        }
    }
}

#[proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
trait Manager {
    fn start_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn stop_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn restart_unit(&self, name: &str, mode: &str) -> zbus::Result<OwnedObjectPath>;
    fn enable_unit_files(
        &self,
        files: &[&str],
        runtime: bool,
        force: bool,
    ) -> zbus::Result<(bool, Vec<(String, String, String)>)>;
    fn disable_unit_files(
        &self,
        files: &[&str],
        runtime: bool,
    ) -> zbus::Result<Vec<(String, String, String)>>;
    fn get_unit(&self, name: &str) -> zbus::Result<OwnedObjectPath>;
}

/// Path encoding for a unit name, e.g. `oauth-front.service` ->
/// `/org/freedesktop/systemd1/unit/oauth_2dfront_2eservice`.
pub fn unit_path(name: &str) -> String {
    let mut out = String::from("/org/freedesktop/systemd1/unit/");
    for c in name.chars() {
        match c {
            '.' => out.push_str("_2e"),
            '-' => out.push_str("_2d"),
            '@' => out.push_str("_40"),
            '_' => out.push_str("_5f"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            c => {
                // Fall back to the general escape: `_<hex>`
                for b in c.to_string().bytes() {
                    out.push_str(&format!("_{b:02x}"));
                }
            }
        }
    }
    out
}

pub struct Systemd {
    conn: zbus::Connection,
}

impl Systemd {
    pub async fn connect() -> zbus::Result<Self> {
        // Session bus, never the system bus (CONTRACTS invariant 5).
        let conn = zbus::Connection::session().await?;
        Ok(Self { conn })
    }

    async fn manager(&self) -> zbus::Result<ManagerProxy<'_>> {
        ManagerProxy::new(&self.conn).await
    }

    /// Read a unit's state in one round trip per property.
    pub async fn state(&self, name: &str) -> UnitState {
        let path = unit_path(name);
        let props: HashMap<String, zbus::zvariant::OwnedVariant> = self
            .conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(unit_interface()),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize().ok())
            .unwrap_or_default();

        let get_str = |k: &str| {
            props
                .get(k)
                .and_then(|v| v.downcast_ref::<&str>().ok().map(str::to_owned))
                .unwrap_or_default()
        };
        let exit_status = props
            .get("ExecMainStatus")
            .and_then(|v| v.downcast_ref::<i32>().ok())
            .unwrap_or(0);

        UnitState {
            active: get_str("ActiveState"),
            sub: get_str("SubState"),
            enabled: !matches!(
                get_str("UnitFileState").as_str(),
                "disabled" | "masked" | ""
            ),
            exit_status,
        }
    }

    /// Subscribe to state changes on the two units. Adds a match rule for
    /// `PropertiesChanged`, then yields the unit name whenever one of them reports
    /// a new `ActiveState`/`SubState`.
    pub async fn watch(
        &self,
    ) -> zbus::Result<tokio::sync::mpsc::UnboundedReceiver<String>> {
        use futures_util::StreamExt;
        use zbus::MessageStream;
        use zbus::message::Type;

        // Setters record errors and stay infallible; only `build()` returns one.
        let rule = zbus::MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .member("PropertiesChanged")
            .arg(0, "org.freedesktop.systemd1.Unit")
            .build()?;
        let mut stream = MessageStream::for_match_rule(rule, &self.conn, None).await?;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let ours: &'static [&'static str] = &[SUPER, FRONT];

        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Some(path) = msg.header().path().map(|p| p.to_string()) else {
                    continue;
                };
                let Some(unit) = ours.iter().find(|u| unit_path(u) == path) else {
                    continue;
                };
                // Only wake the UI for the properties it renders.
                let interesting = msg
                    .body()
                    .deserialize::<(
                        String,
                        HashMap<String, zbus::zvariant::OwnedVariant>,
                        Vec<String>,
                    )>()
                    .map(|(_, changed, _)| {
                        changed.contains_key("ActiveState") || changed.contains_key("SubState")
                    })
                    .unwrap_or(true);
                if interesting && tx.send(unit.to_string()).is_err() {
                    break;
                }
            }
        });

        Ok(rx)
    }

    pub async fn start(&self, name: &str) -> anyhow::Result<()> {
        self.manager().await?.start_unit(name, "replace").await?;
        Ok(())
    }

    pub async fn stop(&self, name: &str) -> anyhow::Result<()> {
        self.manager().await?.stop_unit(name, "replace").await?;
        Ok(())
    }

    pub async fn restart(&self, name: &str) -> anyhow::Result<()> {
        self.manager().await?.restart_unit(name, "replace").await?;
        Ok(())
    }

    pub async fn enable(&self, name: &str, on: bool) -> anyhow::Result<()> {
        let m = self.manager().await?;
        if on {
            m.enable_unit_files(&[name], false, false).await?;
        } else {
            m.disable_unit_files(&[name], false).await?;
        }
        Ok(())
    }
}

fn unit_interface() -> &'static str {
    "org.freedesktop.systemd1.Unit"
}

/// Start order matters: the gateway must answer before the front proxies to it.
/// Both are started, gateway first, and a failure of the gateway aborts the pair.
pub async fn start_all(sd: &Systemd) -> anyhow::Result<()> {
    if let Err(e) = sd.start(SUPER).await {
        anyhow::bail!("supergateway refused to start: {e}. oauth-front not started.");
    }
    sd.start(FRONT).await?;
    Ok(())
}

pub async fn stop_all(sd: &Systemd) -> anyhow::Result<()> {
    // Front first, so nothing proxies to a dying gateway.
    let front = sd.stop(FRONT).await;
    let superres = sd.stop(SUPER).await;
    front?;
    superres?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_path_encodes_dash_and_dot() {
        assert_eq!(
            unit_path("oauth-front.service"),
            "/org/freedesktop/systemd1/unit/oauth_2dfront_2eservice"
        );
        assert_eq!(
            unit_path("supergateway.service"),
            "/org/freedesktop/systemd1/unit/supergateway_2eservice"
        );
    }

    #[test]
    fn headline_names_failure_with_exit_code() {
        let s = UnitState {
            active: "failed".into(),
            sub: "failed".into(),
            enabled: true,
            exit_status: 1,
        };
        assert_eq!(s.headline(), "failed (exit 1)");
        assert!(s.failed());
        assert!(!s.running());
    }

    #[test]
    fn headline_maps_common_states() {
        for (active, want) in [
            ("active", "running"),
            ("inactive", "stopped"),
            ("activating", "starting"),
            ("deactivating", "stopping"),
            ("", "unknown"),
        ] {
            let s = UnitState {
                active: active.into(),
                ..Default::default()
            };
            assert_eq!(s.headline(), want, "state {active:?}");
        }
    }
}
