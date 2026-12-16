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
    /// `Result` from the `Service` interface, e.g. `"exit-code"` or `"timeout"`.
    pub result: String,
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
            "failed" => {
                if !self.result.is_empty()
                    && self.result != "success"
                    && self.result != "exit-code"
                {
                    format!("failed ({}, exit {})", self.result, self.exit_status)
                } else {
                    format!("failed (exit {})", self.exit_status)
                }
            }
            "activating" => "starting".to_string(),
            "deactivating" => "stopping".to_string(),
            "inactive" => "stopped".to_string(),
            "" => "unknown".to_string(),
            other => other.to_string(),
        }
    }
}

/// Result of a paired-unit action, including whether the UI should warn.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionOutcome {
    pub note: String,
    pub is_warning: bool,
}

/// What toggling a unit should actually do, given the pair's current state.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TogglePlan {
    /// Start supergateway first, then oauth-front.
    StartAll,
    /// Start only this unit.
    Start(String),
    /// Stop only this unit.
    Stop(String),
    /// Stop supergateway while oauth-front is still running.
    StopSuperLeavingFront,
}

impl TogglePlan {
    #[allow(dead_code)] // wired in Wave 2 ui-overhaul
    pub fn outcome(&self) -> ActionOutcome {
        match self {
            TogglePlan::StartAll => ActionOutcome {
                note: "started supergateway first, then oauth-front".into(),
                is_warning: false,
            },
            TogglePlan::Start(unit) => ActionOutcome {
                note: format!("started {unit}"),
                is_warning: false,
            },
            TogglePlan::Stop(unit) => ActionOutcome {
                note: format!("stopped {unit}"),
                is_warning: false,
            },
            TogglePlan::StopSuperLeavingFront => ActionOutcome {
                note: "supergateway stopped — oauth-front will answer 502".into(),
                is_warning: true,
            },
        }
    }
}

/// Decide what toggling `unit` means without touching D-Bus (CONTRACTS
/// invariant 1). Starting oauth-front without supergateway must start the pair;
/// stopping supergateway while oauth-front runs warns but proceeds.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub fn plan_toggle(unit: &str, super_running: bool, front_running: bool) -> TogglePlan {
    match unit {
        FRONT if front_running => TogglePlan::Stop(FRONT.to_string()),
        FRONT if !super_running => TogglePlan::StartAll,
        FRONT => TogglePlan::Start(FRONT.to_string()),
        SUPER if super_running && front_running => TogglePlan::StopSuperLeavingFront,
        SUPER if super_running => TogglePlan::Stop(SUPER.to_string()),
        SUPER => TogglePlan::Start(SUPER.to_string()),
        other => TogglePlan::Start(other.to_string()),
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

    /// Read a unit's state. `ActiveState`, `SubState` and `UnitFileState` live on
    /// the `Unit` interface; `ExecMainStatus` and `Result` live on `Service`.
    /// Each `GetAll` fails independently so one unavailable interface degrades
    /// gracefully rather than blanking the whole row.
    pub async fn state(&self, name: &str) -> UnitState {
        let path = unit_path(name);
        let unit_props = self.get_all(path.as_str(), unit_interface()).await;
        let service_props = self
            .get_all(path.as_str(), "org.freedesktop.systemd1.Service")
            .await;

        let get_str = |props: &HashMap<String, zbus::zvariant::OwnedVariant>, k: &str| {
            props
                .get(k)
                .and_then(|v| v.downcast_ref::<&str>().ok().map(str::to_owned))
                .unwrap_or_default()
        };
        let exit_status = service_props
            .get("ExecMainStatus")
            .and_then(|v| v.downcast_ref::<i32>().ok())
            .or_else(|| {
                unit_props
                    .get("ExecMainStatus")
                    .and_then(|v| v.downcast_ref::<i32>().ok())
            })
            .unwrap_or(0);
        let result = get_str(&service_props, "Result");

        UnitState {
            active: get_str(&unit_props, "ActiveState"),
            sub: get_str(&unit_props, "SubState"),
            enabled: !matches!(
                get_str(&unit_props, "UnitFileState").as_str(),
                "disabled" | "masked" | ""
            ),
            exit_status,
            result,
        }
    }

    async fn get_all(
        &self,
        path: &str,
        interface: &str,
    ) -> HashMap<String, zbus::zvariant::OwnedVariant> {
        self.conn
            .call_method(
                Some("org.freedesktop.systemd1"),
                path,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(interface),
            )
            .await
            .ok()
            .and_then(|r| r.body().deserialize().ok())
            .unwrap_or_default()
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

/// Toggle one unit with the paired-unit rules applied (CONTRACTS invariant 1):
/// starting `oauth-front` without `supergateway` starts both in order, and
/// stopping `supergateway` while `oauth-front` runs proceeds with a warning.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub async fn toggle_unit_safe(
    sd: &Systemd,
    unit: &str,
) -> anyhow::Result<ActionOutcome> {
    if unit != SUPER && unit != FRONT {
        let running = sd.state(unit).await.running();
        let plan = if running {
            TogglePlan::Stop(unit.to_string())
        } else {
            TogglePlan::Start(unit.to_string())
        };
        if running {
            sd.stop(unit).await?;
        } else {
            sd.start(unit).await?;
        }
        return Ok(plan.outcome());
    }

    let super_running = sd.state(SUPER).await.running();
    let front_running = sd.state(FRONT).await.running();
    let plan = plan_toggle(unit, super_running, front_running);
    match &plan {
        TogglePlan::StartAll => start_all(sd).await?,
        TogglePlan::Start(name) => sd.start(name).await?,
        TogglePlan::Stop(name) => sd.stop(name).await?,
        TogglePlan::StopSuperLeavingFront => sd.stop(SUPER).await?,
    }
    Ok(plan.outcome())
}

/// Restart the gateway first, then the front. CONTRACTS invariant 6: the
/// gateway must be listening again before `oauth-front` reconnects to it.
#[allow(dead_code)] // wired in Wave 2 ui-overhaul
pub async fn restart_all(sd: &Systemd) -> anyhow::Result<()> {
    sd.restart(SUPER).await?;
    sd.restart(FRONT).await?;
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
            result: "exit-code".into(),
        };
        assert_eq!(s.headline(), "failed (exit 1)");
        assert!(s.failed());
        assert!(!s.running());
    }

    #[test]
    fn headline_includes_service_result_when_informative() {
        let timeout = UnitState {
            active: "failed".into(),
            exit_status: 0,
            result: "timeout".into(),
            ..Default::default()
        };
        assert_eq!(timeout.headline(), "failed (timeout, exit 0)");

        for benign in ["exit-code", "success", ""] {
            let s = UnitState {
                active: "failed".into(),
                exit_status: 3,
                result: benign.into(),
                ..Default::default()
            };
            assert_eq!(
                s.headline(),
                "failed (exit 3)",
                "result {benign:?} should not be repeated"
            );
        }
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

    #[test]
    fn plan_toggle_handles_all_paired_states() {
        // oauth-front running -> always stop it, regardless of supergateway.
        for super_running in [false, true] {
            assert_eq!(
                plan_toggle(FRONT, super_running, true),
                TogglePlan::Stop(FRONT.to_string()),
                "front running, super={super_running}"
            );
        }
        // oauth-front stopped -> start the pair if supergateway is down, else
        // start oauth-front alone.
        assert_eq!(plan_toggle(FRONT, false, false), TogglePlan::StartAll);
        assert_eq!(
            plan_toggle(FRONT, true, false),
            TogglePlan::Start(FRONT.to_string())
        );
        // supergateway running -> warn when front is still running, otherwise
        // stop it cleanly.
        assert_eq!(
            plan_toggle(SUPER, true, true),
            TogglePlan::StopSuperLeavingFront
        );
        assert_eq!(
            plan_toggle(SUPER, true, false),
            TogglePlan::Stop(SUPER.to_string())
        );
        // supergateway stopped -> start it alone (starting front will pair).
        for front_running in [false, true] {
            assert_eq!(
                plan_toggle(SUPER, false, front_running),
                TogglePlan::Start(SUPER.to_string()),
                "super stopped, front={front_running}"
            );
        }
    }

    #[test]
    fn plan_outcomes_carry_notes_and_warnings() {
        let pair = plan_toggle(FRONT, false, false).outcome();
        assert!(!pair.is_warning);
        assert_eq!(pair.note, "started supergateway first, then oauth-front");

        let warn = plan_toggle(SUPER, true, true).outcome();
        assert!(warn.is_warning);
        assert_eq!(warn.note, "supergateway stopped — oauth-front will answer 502");

        for (unit, super_running, front_running) in [
            (SUPER, false, false),
            (FRONT, true, false),
            (FRONT, true, true),
            (SUPER, true, false),
        ] {
            let outcome = plan_toggle(unit, super_running, front_running).outcome();
            assert!(!outcome.is_warning, "unexpected warning for {unit}");
            assert!(!outcome.note.is_empty());
        }
    }
}
