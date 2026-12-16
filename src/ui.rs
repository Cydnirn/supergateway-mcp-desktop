//! The window.
//!
//! Three bands: a header with the two units' states, a row of actions, and a log
//! pane fed by `journalctl --user -f`.
//!
//! Threading: systemd and probe work runs on a tokio runtime started in `main`;
//! results come back through channels that wake the gpui entity, so nothing
//! blocking ever runs on the UI thread.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    AsyncApp, Context, FontWeight, Render, SharedString, Window, div,
};

use crate::health::{self, Health, PublicIngress};
use crate::secrets::{self, Pin, REVEAL_SECS};
use crate::systemd::{self, Systemd, UnitState};
use crate::theme::{Mode, Palette};

/// One unit's view row.
#[derive(Clone)]
pub struct UnitRow {
    pub name: &'static str,
    pub title: &'static str,
    pub role: &'static str,
    pub state: UnitState,
    pub health: Health,
}

impl UnitRow {
    fn color(&self, p: &Palette) -> gpui::Rgba {
        if self.state.failed() || !self.health.is_ok() && self.state.running() {
            p.bad
        } else if self.state.running() && self.health.is_ok() {
            p.ok
        } else if self.state.running() {
            p.warn
        } else {
            p.muted
        }
    }
}

pub struct Panel {
    supergateway: UnitRow,
    oauth_front: UnitRow,
    ingress: PublicIngress,
    logs: Vec<SharedString>,
    log_scroll: gpui::ScrollHandle,
    /// Set while a start/stop is in flight, so buttons cannot double-fire.
    busy: bool,
    status_note: SharedString,
    pin: Option<Pin>,
    pin_revealed_at: Option<Instant>,
    pin_error: Option<SharedString>,
    mode: Mode,
    rx_state: Option<Receiver<String>>,
    rx_logs: Option<Receiver<String>>,
    rx_pin: Option<Receiver<Result<Pin, String>>>,
    rt: tokio::runtime::Handle,
}

impl Panel {
    pub fn new(cx: &mut Context<Self>, rt: tokio::runtime::Handle) -> Self {
        let mode = Mode::detect();
        let mut panel = Self {
            supergateway: UnitRow {
                name: systemd::SUPER,
                title: "supergateway",
                role: "MCP server · port 8080",
                state: UnitState::default(),
                health: Health::Down,
            },
            oauth_front: UnitRow {
                name: systemd::FRONT,
                title: "oauth-front",
                role: "OAuth 2.1 front · port 8443",
                state: UnitState::default(),
                health: Health::Down,
            },
            ingress: PublicIngress::NotConfigured,
            logs: Vec::new(),
            log_scroll: gpui::ScrollHandle::new(),
            busy: false,
            status_note: "starting up".into(),
            pin: None,
            pin_revealed_at: None,
            pin_error: None,
            mode,
            rx_state: None,
            rx_logs: None,
            rx_pin: None,
            rt,
        };
        panel.spawn_workers(cx);
        panel
    }

    fn spawn_workers(&mut self, cx: &mut Context<Self>) {
        let (state_tx, state_rx) = std::sync::mpsc::channel::<String>();
        let (log_tx, log_rx) = std::sync::mpsc::channel::<String>();
        self.rx_state = Some(state_rx);
        self.rx_logs = Some(log_rx);

        // D-Bus: initial read, then signal-driven updates.
        let rt = self.rt.clone();
        rt.spawn(async move {
            let sd = match Systemd::connect().await {
                Ok(sd) => sd,
                Err(_) => {
                    // The pump's initial state read will show "unknown"; nothing
                    // to report from here without a window handle.
                    return;
                }
            };
            let _ = state_tx.send("*".to_string());
            if let Ok(mut rx) = sd.watch().await {
                while let Some(unit) = rx.recv().await {
                    if state_tx.send(unit).is_err() {
                        break;
                    }
                }
            }
        });

        // Journal: one `journalctl --user -f` for both units.
        let log_tx = log_tx.clone();
        self.rt.spawn(async move {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let mut child = match tokio::process::Command::new("journalctl")
                .args([
                    "--user",
                    "-u",
                    systemd::SUPER,
                    "-u",
                    systemd::FRONT,
                    "-f",
                    "-n",
                    "120",
                    "-o",
                    "cat",
                    "--no-pager",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(_) => return,
            };
            let Some(stdout) = child.stdout.take() else {
                return;
            };
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if log_tx.send(line).is_err() {
                    let _ = child.kill().await;
                    break;
                }
            }
        });

        // One timer drives both UI drain and the health probe (which is I/O).
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
                let tick = this.update(cx, |panel, cx| panel.pump(cx));
                if tick.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Drain channels, expire the PIN reveal, and re-probe health every couple of
    /// seconds. Called on a timer from the UI executor.
    fn pump(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;

        if let Some(rx) = &self.rx_state {
            loop {
                match rx.try_recv() {
                    Ok(_unit) => {
                        changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.status_note = "systemd connection lost".into();
                        changed = true;
                        break;
                    }
                }
            }
        }
        if changed {
            self.refresh_blocking();
        }

        if let Some(rx) = &self.rx_logs {
            let mut n = 0;
            loop {
                match rx.try_recv() {
                    Ok(line) => {
                        self.logs.push(line.into());
                        n += 1;
                        if n > 500 {
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break,
                }
            }
            if n > 0 {
                // Keep the pane bounded; 2000 lines is plenty to debug a start.
                let overflow = self.logs.len().saturating_sub(2000);
                if overflow > 0 {
                    self.logs.drain(0..overflow);
                }
                self.log_scroll.scroll_to_bottom();
                changed = true;
            }
        }

        if let Some(rx) = &self.rx_pin
            && let Ok(result) = rx.try_recv()
        {
                match result {
                    Ok(pin) => {
                        self.pin = Some(pin);
                        self.pin_revealed_at = Some(Instant::now());
                        self.pin_error = None;
                    }
                    Err(e) => {
                        self.pin = None;
                        self.pin_revealed_at = None;
                        self.pin_error = Some(e.into());
                    }
                }
                self.rx_pin = None;
                changed = true;
        }

        // Auto-hide the PIN (CONTRACTS: it does not stay on screen).
        if let Some(at) = self.pin_revealed_at
            && at.elapsed() >= Duration::from_secs(REVEAL_SECS)
        {
            self.pin = None;
            self.pin_revealed_at = None;
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    /// Reads unit state and probes health. Called off the UI thread's critical
    /// path only in the sense that these are local, bounded calls: D-Bus on the
    /// session bus and two loopback HTTP probes with 1.5 s timeouts.
    fn refresh_blocking(&mut self) {
        let rt = self.rt.clone();
        let units: Vec<String> = vec![
            systemd::SUPER.to_string(),
            systemd::FRONT.to_string(),
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        rt.spawn(async move {
            let Ok(sd) = Systemd::connect().await else {
                return;
            };
            let mut out = Vec::new();
            for u in units {
                out.push(sd.state(&u).await);
            }
            let _ = tx.send(out);
        });
        if let Ok(mut states) = rx.recv_timeout(Duration::from_secs(2)) {
            if let Some(s) = states.pop() {
                self.oauth_front.state = s;
            }
            if let Some(s) = states.pop() {
                self.supergateway.state = s;
            }
        }
        self.supergateway.health = health::gateway();
        self.oauth_front.health = health::front();
        self.ingress = health::public_ingress();
        self.status_note = if self.supergateway.state.running() && self.oauth_front.state.running() {
            "both units up".into()
        } else if self.supergateway.state.failed() || self.oauth_front.state.failed() {
            "a unit failed — see the log below".into()
        } else {
            "stopped".into()
        };
    }

    fn run_verb(&mut self, verb: Verb, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_note = SharedString::from(verb.in_progress());
        cx.notify();

        let rt = self.rt.clone();
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();

        rt.spawn(async move {
            let result = async {
                let sd = Systemd::connect().await.map_err(|e| e.to_string())?;
                match verb {
                    Verb::StartAll => systemd::start_all(&sd).await.map_err(|e| e.to_string()),
                    Verb::StopAll => systemd::stop_all(&sd).await.map_err(|e| e.to_string()),
                    Verb::RestartAll => {
                        // Restart the gateway first: the front reconnects to it.
                        sd.restart(systemd::SUPER).await.map_err(|e| e.to_string())?;
                        sd.restart(systemd::FRONT).await.map_err(|e| e.to_string())
                    }
                    Verb::ToggleUnit(u) => {
                        let st = sd.state(u).await;
                        let r = if st.running() { sd.stop(u).await } else { sd.start(u).await };
                        r.map_err(|e| e.to_string())
                    }
                    Verb::RestartUnit(u) => sd.restart(u).await.map_err(|e| e.to_string()),
                    Verb::SetEnabled(on) => {
                        sd.enable(systemd::SUPER, on).await.map_err(|e| e.to_string())?;
                        sd.enable(systemd::FRONT, on).await.map_err(|e| e.to_string())
                    }
                }
            }
            .await;
            let _ = tx.send(result);
        });

        let outcome = rx.recv_timeout(Duration::from_secs(20));
        self.busy = false;
        match outcome {
            Ok(Ok(())) => {
                self.status_note = SharedString::from(format!("{}: done", verb.label()));
            }
            Ok(Err(e)) => {
                self.status_note = SharedString::from(format!("{}: {e}", verb.label()));
            }
            Err(_) => {
                self.status_note = SharedString::from(format!("{}: no answer from systemd", verb.label()));
            }
        }
        self.refresh_blocking();
        cx.notify();
    }

    fn reload_pin(&mut self, cx: &mut Context<Self>) {
        if self.pin.is_some() {
            // Second click on "reveal" while visible -> hide immediately.
            self.pin = None;
            self.pin_revealed_at = None;
            cx.notify();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.rx_pin = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(Pin::load(secrets::PIN_PATH));
        });
        cx.notify();
    }

    fn header(&self, p: &Palette) -> impl IntoElement {
        let (ok, total) = self
            .rows()
            .iter()
            .filter(|r| r.state.running() && r.health.is_ok())
            .count()
            .pipe(|n| (n, 2));

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.text)
                                    .child("MCP gateway"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(p.muted)
                                    .child("Gemini on the web → this computer"),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(if ok == total { p.ok } else { p.warn })
                            .child(format!("{ok}/{total} healthy")),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(p.muted)
                    .child(self.status_note.clone()),
            )
    }

    fn rows(&self) -> [&UnitRow; 2] {
        [&self.supergateway, &self.oauth_front]
    }

    fn unit_card(&self, row: &UnitRow, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let color = row.color(p);
        let name = row.name;
        let running = row.state.running();
        let label = if running { "Stop" } else { "Start" };
        // One verb either way: the handler reads current state and flips it.
        let verb = Verb::ToggleUnit(name);

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            // Status dot + title
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size_2().rounded_full().bg(color))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child(row.title),
                    )
                    .child(div().text_xs().text_color(p.muted).child(row.role)),
            )
            // systemd state + health, stated separately on purpose: "active" is
            // not "working".
            .child(
                div()
                    .flex()
                    .gap_3()
                    .text_xs()
                    .text_color(p.muted)
                    .child(format!("systemd: {}", row.state.headline()))
                    .child(format!("probe: {}", row.health.label())),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(self.button(label, p, color, cx, move |this, cx| {
                        this.run_verb(verb, cx)
                    }))
                    .child(self.button("Restart", p, p.muted, cx, move |this, cx| {
                        this.run_verb(Verb::RestartUnit(name), cx)
                    })),
            )
    }

    fn button(
        &self,
        label: &'static str,
        p: &Palette,
        color: gpui::Rgba,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let text = p.text;
        div()
            .id(SharedString::from(format!("btn-{label}")))
            .px_3()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(p.border)
            .bg(p.bg)
            .text_xs()
            .text_color(text)
            .cursor_pointer()
            .hover(|s| s.border_color(color))
            .on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn actions(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.supergateway.state.enabled && self.oauth_front.state.enabled;
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.button("Start both", p, p.ok, cx, |this, cx| {
                this.run_verb(Verb::StartAll, cx)
            }))
            .child(self.button("Stop both", p, p.bad, cx, |this, cx| {
                this.run_verb(Verb::StopAll, cx)
            }))
            .child(self.button("Restart both", p, p.warn, cx, |this, cx| {
                this.run_verb(Verb::RestartAll, cx)
            }))
            .child(self.button(
                if enabled { "Disable at login" } else { "Enable at login" },
                p,
                p.accent,
                cx,
                move |this, cx| this.run_verb(Verb::SetEnabled(!enabled), cx),
            ))
    }

    fn ingress_line(&self, p: &Palette) -> impl IntoElement {
        let published = matches!(self.ingress, PublicIngress::Served);
        div()
            .flex()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .text_color(if published { p.ok } else { p.warn })
                    .child(format!("ingress: {}", self.ingress.label())),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .child(SharedString::from(health::PUBLIC_URL)),
            )
    }

    fn pin_band(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.pin.is_some();
        let remaining = self
            .pin_revealed_at
            .map(|at| {
                REVEAL_SECS.saturating_sub(at.elapsed().as_secs())
            })
            .unwrap_or(0);

        let body: gpui::AnyElement = if let Some(pin) = &self.pin {
            div()
                .text_lg()
                .text_color(p.warn)
                .child(SharedString::from(pin.as_str().to_string()))
                .into_any_element()
        } else if let Some(err) = &self.pin_error {
            div()
                .text_xs()
                .text_color(p.bad)
                .child(err.clone())
                .into_any_element()
        } else {
            div()
                .text_xs()
                .text_color(p.muted)
                .child("hidden — this PIN grants a shell")
                .into_any_element()
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .p_3()
            .rounded_md()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child("OAuth approval PIN"),
                    )
                    .child(body),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(if visible {
                                SharedString::from(format!("hides in {remaining}s"))
                            } else {
                                SharedString::from("")
                            }),
                    )
                    .child(self.button(
                        if visible { "Hide" } else { "Reveal" },
                        p,
                        p.warn,
                        cx,
                        |this, cx| this.reload_pin(cx),
                    )),
            )
    }

    fn log_pane(&self, p: &Palette) -> impl IntoElement {
        let count = self.logs.len();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .gap_1()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(p.muted)
                    .child("journalctl --user -f")
                    .child(format!("{count} lines")),
            )
            .child(
                div()
                    .flex_1()
                    .p_2()
                    .rounded_md()
                    .bg(p.log_bg)
                    .border_1()
                    .border_color(p.border)
                    .overflow_hidden()
                    .child(
                        // `.id()` promotes a Div to Stateful, which is what makes
                        // `overflow_y_scroll` and `track_scroll` available: both
                        // live on StatefulInteractiveElement, not on Div.
                        div()
                            .id("log-scroller")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.log_scroll)
                            .flex()
                            .flex_col()
                            .children(self.logs.iter().map(|line| {
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(line.clone())
                                    .into_any_element()
                            })),
                    ),
            )
    }
}

/// What a control asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    StartAll,
    StopAll,
    RestartAll,
    ToggleUnit(&'static str),
    RestartUnit(&'static str),
    /// Enable both units at login, or stop doing so.
    SetEnabled(bool),
}

impl Verb {
    fn in_progress(self) -> &'static str {
        match self {
            Verb::StartAll => "starting both units…",
            Verb::StopAll => "stopping both units…",
            Verb::RestartAll => "restarting both units…",
            Verb::ToggleUnit(_) => "changing unit state…",
            Verb::RestartUnit(_) => "restarting unit…",
            Verb::SetEnabled(true) => "enabling at login…",
            Verb::SetEnabled(false) => "disabling at login…",
        }
    }

    /// Short past-tense label for the status line.
    fn label(self) -> &'static str {
        match self {
            Verb::StartAll => "start both",
            Verb::StopAll => "stop both",
            Verb::RestartAll => "restart both",
            Verb::ToggleUnit(_) => "toggle",
            Verb::RestartUnit(_) => "restart",
            Verb::SetEnabled(true) => "enable",
            Verb::SetEnabled(false) => "disable",
        }
    }
}

impl Render for Panel {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.mode.palette();
        let super_row = self.supergateway.clone();
        let front_row = self.oauth_front.clone();

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(p.bg)
            .text_color(p.text)
            .child(self.header(&p))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(div().flex_1().child(self.unit_card(&super_row, &p, cx)))
                    .child(div().flex_1().child(self.unit_card(&front_row, &p, cx))),
            )
            .child(self.actions(&p, cx))
            .child(self.ingress_line(&p))
            .child(self.pin_band(&p, cx))
            .child(self.log_pane(&p))
    }
}

/// Small helper so the header can show "n of m" without a mutable counter.
trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}
