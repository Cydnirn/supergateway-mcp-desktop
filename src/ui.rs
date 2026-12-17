//! The window.
//!
//! Three bands: a header with the two units' states, a row of actions, and a log
//! pane fed by `journalctl --user -f`.
//!
//! Threading: systemd and probe work runs on a tokio runtime started in `main`;
//! results come back through channels that wake the gpui entity, so nothing
//! blocking ever runs on the UI thread.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{AsyncApp, Context, FontWeight, Render, SharedString, Window, div, px};

use crate::health::{self, Health, PublicIngress};
use crate::scrollbar;
use crate::secrets::{self, Pin, REVEAL_SECS};
use crate::systemd::{self, ActionOutcome, Systemd, UnitState};
use crate::theme::{Mode, Palette};

const MAX_LOG_LINES: usize = 2000;
const WARN_SUPER_DOWN: &str = "supergateway stopped — oauth-front will answer 502";
const COPY_FEEDBACK: Duration = Duration::from_secs(2);
const SERVE_CMD: &str = "tailscale serve --bg --https=443 http://127.0.0.1:8443";
const FUNNEL_CMD: &str = "tailscale funnel --bg --https=443 http://127.0.0.1:8443";
const GEMINI_URL: &str = "https://gemini.google.com";
const TAILSCALE_ADMIN_URL: &str = "https://login.tailscale.com/f/funnel?node=nVY33WoH3721CNTRL";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Status,
    Connect,
}

/// Values that click-to-copy can place on the clipboard. The PIN's text is
/// supplied from the in-memory `Pin` only while revealed, never held here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyTarget {
    McpUrl,
    ServeCmd,
    FunnelCmd,
    Pin,
}

impl CopyTarget {
    fn text(self) -> Option<&'static str> {
        match self {
            CopyTarget::McpUrl => Some(health::PUBLIC_URL),
            CopyTarget::ServeCmd => Some(SERVE_CMD),
            CopyTarget::FunnelCmd => Some(FUNNEL_CMD),
            CopyTarget::Pin => None,
        }
    }
}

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
    fn id_scope(&self) -> &'static str {
        if self.name == systemd::SUPER {
            "super"
        } else {
            "front"
        }
    }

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

/// One complete background observation of the system.
#[derive(Clone, Debug)]
struct Snapshot {
    super_state: UnitState,
    front_state: UnitState,
    super_health: Health,
    front_health: Health,
    ingress: PublicIngress,
    dbus_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Warning,
    Error,
}

/// The status line's text plus how loudly to render it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VerbNotice {
    message: String,
    kind: NoticeKind,
}

impl VerbNotice {
    fn info(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: NoticeKind::Info,
        }
    }

    fn warning(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: NoticeKind::Warning,
        }
    }

    fn error(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            kind: NoticeKind::Error,
        }
    }
}

/// The result of one control action, sent back from its tokio task.
#[derive(Clone, Debug)]
struct VerbDone {
    verb: Verb,
    outcome: Result<ActionOutcome, String>,
}

/// Which unit a log line came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogSource {
    Super,
    Front,
}

impl LogSource {
    fn tag(self) -> &'static str {
        match self {
            LogSource::Super => "[supergateway]",
            LogSource::Front => "[oauth-front]",
        }
    }
}

/// One journal line paired with its source unit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub source: LogSource,
    pub line: SharedString,
}

/// Which units' log lines the pane currently shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LogFilter {
    #[default]
    All,
    Super,
    Front,
}

impl LogFilter {
    fn matches(self, source: LogSource) -> bool {
        match self {
            LogFilter::All => true,
            LogFilter::Super => source == LogSource::Super,
            LogFilter::Front => source == LogSource::Front,
        }
    }

    fn label(self) -> &'static str {
        match self {
            LogFilter::All => "All",
            LogFilter::Super => "supergateway",
            LogFilter::Front => "oauth-front",
        }
    }
}

pub struct Panel {
    supergateway: UnitRow,
    oauth_front: UnitRow,
    ingress: PublicIngress,
    logs: Vec<LogEntry>,
    log_filter: LogFilter,
    log_follow: bool,
    log_scroll: gpui::ScrollHandle,
    /// Set while a start/stop is in flight, so buttons cannot double-fire.
    busy: bool,
    status: VerbNotice,
    /// A verb outcome that background refreshes must not overwrite until the
    /// user acts or the warning's condition clears.
    verb_notice: Option<VerbNotice>,
    dbus_error: Option<String>,
    pin: Option<Pin>,
    pin_revealed_at: Option<Instant>,
    /// Last countdown value rendered, so the UI repaints on each 1 s tick.
    pin_last_remaining: Option<u64>,
    pin_error: Option<SharedString>,
    mode: Mode,
    page: Page,
    connect_scroll: gpui::ScrollHandle,
    /// Which copyable value was last clicked and when, for the inline
    /// "Copied" confirmation. Expires on the UI pump tick.
    copied: Option<(CopyTarget, Instant)>,
    refresh_tx: tokio::sync::mpsc::UnboundedSender<()>,
    rx_snapshot: Option<Receiver<Snapshot>>,
    rx_verb: Option<Receiver<VerbDone>>,
    rx_logs: Option<Receiver<LogEntry>>,
    rx_pin: Option<Receiver<Result<Pin, String>>>,
    rt: tokio::runtime::Handle,
    /// Set while the primary button is held on the client-side titlebar's drag
    /// area; the next mouse move hands the drag to the compositor.
    titlebar_drag: Rc<Cell<bool>>,
}

impl Panel {
    pub fn new(cx: &mut Context<Self>, rt: tokio::runtime::Handle) -> Self {
        let mode = Mode::detect();
        let (refresh_tx, refresh_rx) = tokio::sync::mpsc::unbounded_channel();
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
            log_filter: LogFilter::All,
            log_follow: true,
            log_scroll: gpui::ScrollHandle::new(),
            busy: false,
            status: VerbNotice::info("starting up"),
            verb_notice: None,
            dbus_error: None,
            pin: None,
            pin_revealed_at: None,
            pin_last_remaining: None,
            pin_error: None,
            mode,
            page: Page::Status,
            connect_scroll: gpui::ScrollHandle::new(),
            copied: None,
            refresh_tx,
            rx_snapshot: None,
            rx_verb: None,
            rx_logs: None,
            rx_pin: None,
            rt,
            titlebar_drag: Rc::new(Cell::new(false)),
        };
        panel.spawn_workers(cx, refresh_rx);
        panel
    }

    fn spawn_workers(
        &mut self,
        cx: &mut Context<Self>,
        refresh_rx: tokio::sync::mpsc::UnboundedReceiver<()>,
    ) {
        let (snapshot_tx, snapshot_rx) = std::sync::mpsc::channel::<Snapshot>();
        let (log_tx, log_rx) = std::sync::mpsc::channel::<LogEntry>();
        self.rx_snapshot = Some(snapshot_rx);
        self.rx_logs = Some(log_rx);

        // Wake the coordinator once at startup; the interval covers the rest.
        let _ = self.refresh_tx.send(());

        // D-Bus signal watcher: translates unit changes into refresh triggers.
        // It reconnects on its own so a bus restart does not leave the UI stale.
        let refresh_tx_watch = self.refresh_tx.clone();
        self.rt.spawn(async move {
            loop {
                if let Ok(sd) = Systemd::connect().await
                    && let Ok(mut rx) = sd.watch().await
                {
                    while rx.recv().await.is_some() {
                        if refresh_tx_watch.send(()).is_err() {
                            return;
                        }
                    }
                }
                if refresh_tx_watch.is_closed() {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });

        // Coordinator: reads D-Bus state and probes health off the UI thread,
        // once per trigger and at least every 5 seconds.
        self.rt.spawn(async move {
            let mut refresh_rx = refresh_rx;
            let mut ticker = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(5),
                Duration::from_secs(5),
            );
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut sd: Option<Systemd> = None;
            loop {
                tokio::select! {
                    _ = ticker.tick() => {}
                    trigger = refresh_rx.recv() => {
                        if trigger.is_none() {
                            break;
                        }
                    }
                }
                let snapshot = build_snapshot(&mut sd).await;
                if snapshot_tx.send(snapshot).is_err() {
                    break;
                }
            }
        });

        // Journal: one `journalctl --user -f` stream per unit, each killed when
        // its task drops.
        for source in [LogSource::Super, LogSource::Front] {
            let unit = match source {
                LogSource::Super => systemd::SUPER,
                LogSource::Front => systemd::FRONT,
            };
            let log_tx = log_tx.clone();
            self.rt.spawn(async move {
                use tokio::io::{AsyncBufReadExt, BufReader};
                let mut child = match tokio::process::Command::new("journalctl")
                    .args([
                        "--user",
                        "-u",
                        unit,
                        "-f",
                        "-n",
                        "120",
                        "-o",
                        "cat",
                        "--no-pager",
                    ])
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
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
                    if log_tx.send(LogEntry { source, line: line.into() }).is_err() {
                        let _ = child.kill().await;
                        break;
                    }
                }
            });
        }

        // UI drain ticker.
        cx.spawn(async move |this: gpui::WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let tick = this.update(cx, |panel, cx| panel.pump(cx));
                if tick.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Drain channels, expire the PIN reveal, and animate the countdown. Called
    /// on a timer from the UI executor; never blocks on I/O.
    fn pump(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;

        let mut snapshots = Vec::new();
        let mut snapshot_lost = false;
        if let Some(rx) = &self.rx_snapshot {
            loop {
                match rx.try_recv() {
                    Ok(snapshot) => snapshots.push(snapshot),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        snapshot_lost = true;
                        break;
                    }
                }
            }
        }
        for snapshot in snapshots {
            self.apply_snapshot(snapshot);
            changed = true;
        }
        if snapshot_lost {
            self.dbus_error = Some("systemd coordinator stopped".into());
            if !self.busy {
                self.recompute_status();
            }
            changed = true;
        }

        let verb_result = self.rx_verb.as_ref().map(|rx| rx.try_recv());
        match verb_result {
            Some(Ok(done)) => {
                self.rx_verb = None;
                self.busy = false;
                let notice = verb_notice(done.verb, done.outcome);
                self.status = notice.clone();
                self.verb_notice = Some(notice);
                let _ = self.refresh_tx.send(());
                changed = true;
            }
            Some(Err(TryRecvError::Empty)) => {}
            Some(Err(TryRecvError::Disconnected)) => {
                self.rx_verb = None;
                self.busy = false;
                let notice = VerbNotice::error("control task stopped unexpectedly");
                self.status = notice.clone();
                self.verb_notice = Some(notice);
                changed = true;
            }
            None => {}
        }

        if let Some(rx) = &self.rx_logs {
            let mut received = 0;
            loop {
                match rx.try_recv() {
                    Ok(entry) => {
                        self.logs.push(entry);
                        received += 1;
                        if received > 500 {
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break,
                }
            }
            if received > 0 {
                let overflow = self.logs.len().saturating_sub(MAX_LOG_LINES);
                if overflow > 0 {
                    self.logs.drain(0..overflow);
                }
                if self.log_follow {
                    self.log_scroll.scroll_to_bottom();
                }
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
                    self.pin_last_remaining = Some(REVEAL_SECS);
                    self.pin_error = None;
                }
                Err(e) => {
                    self.pin = None;
                    self.pin_revealed_at = None;
                    self.pin_last_remaining = None;
                    self.pin_error = Some(e.into());
                }
            }
            self.rx_pin = None;
            changed = true;
        }

        // Auto-hide the PIN (CONTRACTS: it does not stay on screen) and repaint
        // once for every displayed second so the countdown ticks smoothly.
        if let Some(at) = self.pin_revealed_at {
            if at.elapsed() >= Duration::from_secs(REVEAL_SECS) {
                self.pin = None;
                self.pin_revealed_at = None;
                self.pin_last_remaining = None;
                changed = true;
            } else {
                let remaining = REVEAL_SECS.saturating_sub(at.elapsed().as_secs());
                if self.pin_last_remaining != Some(remaining) {
                    self.pin_last_remaining = Some(remaining);
                    changed = true;
                }
            }
        }

        // Clear the transient click-to-copy confirmation.
        if let Some((_, at)) = self.copied
            && at.elapsed() >= COPY_FEEDBACK
        {
            self.copied = None;
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        self.supergateway.state = snapshot.super_state;
        self.supergateway.health = snapshot.super_health;
        self.oauth_front.state = snapshot.front_state;
        self.oauth_front.health = snapshot.front_health;
        self.ingress = snapshot.ingress;
        self.dbus_error = snapshot.dbus_error;

        if let Some(notice) = &self.verb_notice
            && should_clear_notice(
                notice,
                self.dbus_error.as_deref(),
                &self.supergateway.state,
                &self.oauth_front.state,
                &self.supergateway.health,
                &self.oauth_front.health,
            )
        {
            self.verb_notice = None;
        }
        // Keep the in-progress verb text on screen while the action runs.
        if !self.busy {
            self.recompute_status();
        }
    }

    fn recompute_status(&mut self) {
        let status = resolve_status(
            self.verb_notice.as_ref(),
            self.dbus_error.as_deref(),
            &self.supergateway.state,
            &self.oauth_front.state,
            &self.supergateway.health,
            &self.oauth_front.health,
        );
        self.status = status;
    }

    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.verb_notice = None;
        self.recompute_status();
        cx.notify();
    }

    fn run_verb(&mut self, verb: Verb, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.verb_notice = None;
        self.status = VerbNotice::info(verb.in_progress());
        cx.notify();

        let rt = self.rt.clone();
        let (tx, rx) = std::sync::mpsc::channel::<VerbDone>();
        self.rx_verb = Some(rx);

        rt.spawn(async move {
            let result = tokio::time::timeout(Duration::from_secs(20), async {
                let sd = Systemd::connect()
                    .await
                    .map_err(|e| format!("systemd: {e}"))?;
                match verb {
                    Verb::StartAll => systemd::start_all(&sd)
                        .await
                        .map(|()| verb.success_outcome())
                        .map_err(|e| e.to_string()),
                    Verb::StopAll => systemd::stop_all(&sd)
                        .await
                        .map(|()| verb.success_outcome())
                        .map_err(|e| e.to_string()),
                    Verb::RestartAll => systemd::restart_all(&sd)
                        .await
                        .map(|()| verb.success_outcome())
                        .map_err(|e| e.to_string()),
                    Verb::ToggleUnit(unit) => systemd::toggle_unit_safe(&sd, unit)
                        .await
                        .map_err(|e| e.to_string()),
                    Verb::RestartUnit(unit) => sd
                        .restart(unit)
                        .await
                        .map(|()| verb.success_outcome())
                        .map_err(|e| e.to_string()),
                    Verb::SetEnabled(on) => async {
                        sd.enable(systemd::SUPER, on)
                            .await
                            .map_err(|e| e.to_string())?;
                        sd.enable(systemd::FRONT, on)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(verb.success_outcome())
                    }
                    .await,
                }
            })
            .await;
            let outcome = match result {
                Ok(r) => r,
                Err(_) => Err("no answer from systemd".to_string()),
            };
            let _ = tx.send(VerbDone { verb, outcome });
        });
    }

    fn reload_pin(&mut self, cx: &mut Context<Self>) {
        if self.pin.is_some() {
            // Second click on "reveal" while visible -> hide immediately.
            self.pin = None;
            self.pin_revealed_at = None;
            self.pin_last_remaining = None;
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

    fn set_log_filter(&mut self, filter: LogFilter, cx: &mut Context<Self>) {
        self.log_filter = filter;
        if self.log_follow {
            self.log_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn toggle_log_follow(&mut self, cx: &mut Context<Self>) {
        self.log_follow = !self.log_follow;
        if self.log_follow {
            self.log_scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn clear_logs(&mut self, cx: &mut Context<Self>) {
        self.logs.clear();
        cx.notify();
    }

    /// Keep Follow in step with the user's manual scrolling: scrolling away
    /// from the bottom pauses tailing, returning to the bottom resumes it.
    fn sync_log_follow(&mut self, cx: &mut Context<Self>) {
        let max = self.log_scroll.max_offset().y;
        let at_bottom =
            max <= px(0.0) || self.log_scroll.offset().y <= -max + px(1.0);
        if self.log_follow != at_bottom {
            self.log_follow = at_bottom;
            cx.notify();
        }
    }

    fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            cx.notify();
        }
    }

    fn copy_target(&mut self, target: CopyTarget, cx: &mut Context<Self>) {
        let text = match target {
            // Only reachable while the PIN is already revealed; copying is an
            // explicit click on the shown PIN, never a file read.
            CopyTarget::Pin => self.pin.as_ref().map(|pin| pin.as_str().to_string()),
            _ => target.text().map(str::to_string),
        };
        let Some(text) = text else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.copied = Some((target, Instant::now()));
        cx.notify();
    }

    fn is_copied(&self, target: CopyTarget) -> bool {
        matches!(&self.copied, Some((current, _)) if *current == target)
    }

    fn copied_label(&self, target: CopyTarget, p: &Palette) -> impl IntoElement {
        let active = self.is_copied(target);
        div()
            .text_xs()
            .text_color(if active { p.ok } else { p.muted })
            .child(if active { "Copied" } else { "click to copy" })
    }

    fn copyable_url(&self, id: &'static str, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let copied = self.is_copied(CopyTarget::McpUrl);
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .text_color(if copied { p.ok } else { p.accent })
            .hover(|s| s.text_color(p.text))
            .on_click(cx.listener(|this, _, _, cx| this.copy_target(CopyTarget::McpUrl, cx)))
            .child(SharedString::from(health::PUBLIC_URL))
    }

    fn header(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let (ok, total) = self
            .rows()
            .iter()
            .filter(|r| r.state.running() && r.health.is_ok())
            .count()
            .pipe(|n| (n, 2));
        let status_color = match self.status.kind {
            NoticeKind::Error => p.bad,
            NoticeKind::Warning => p.warn,
            NoticeKind::Info => p.muted,
        };
        let show_dismiss = self.verb_notice.is_some()
            && !self.busy
            && matches!(self.status.kind, NoticeKind::Warning | NoticeKind::Error);

        let mut status_row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(status_color)
                    .child(SharedString::from(self.status.message.clone())),
            );
        if show_dismiss {
            status_row = status_row.child(self.button(
                "btn-status-dismiss",
                "Dismiss",
                p,
                p.muted,
                false,
                false,
                cx,
                |this, cx| this.dismiss_notice(cx),
            ));
        }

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
            .child(status_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.button(
                        "btn-tab-status",
                        "Status",
                        p,
                        p.accent,
                        false,
                        self.page == Page::Status,
                        cx,
                        |this, cx| this.set_page(Page::Status, cx),
                    ))
                    .child(self.button(
                        "btn-tab-connect",
                        "Connect",
                        p,
                        p.accent,
                        false,
                        self.page == Page::Connect,
                        cx,
                        |this, cx| this.set_page(Page::Connect, cx),
                    )),
            )
    }

    fn rows(&self) -> [&UnitRow; 2] {
        [&self.supergateway, &self.oauth_front]
    }

    fn unit_card(&self, row: &UnitRow, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let color = row.color(p);
        let name = row.name;
        let scope = row.id_scope();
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
                    .child(self.button(
                        format!("btn-{scope}-toggle"),
                        label,
                        p,
                        color,
                        self.busy,
                        false,
                        cx,
                        move |this, cx| this.run_verb(verb, cx),
                    ))
                    .child(self.button(
                        format!("btn-{scope}-restart"),
                        "Restart",
                        p,
                        p.muted,
                        self.busy,
                        false,
                        cx,
                        move |this, cx| this.run_verb(Verb::RestartUnit(name), cx),
                    )),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        p: &Palette,
        color: gpui::Rgba,
        disabled: bool,
        active: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let id: SharedString = id.into();
        let label: SharedString = label.into();
        let text_color = if disabled {
            p.muted
        } else if active {
            p.accent
        } else {
            p.text
        };
        let border_color = if disabled {
            p.muted
        } else if active {
            p.accent
        } else {
            p.border
        };
        let el = div()
            .id(id)
            .px_3()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(border_color)
            .bg(if active { p.surface } else { p.bg })
            .text_xs()
            .text_color(text_color);
        let el = if disabled {
            el
        } else {
            el.cursor_pointer().hover(|s| s.border_color(color))
        };
        el.on_click(cx.listener(move |this, _, _, cx| action(this, cx)))
            .child(label)
    }

    fn actions(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.supergateway.state.enabled && self.oauth_front.state.enabled;
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.button(
                "btn-start-all",
                "Start both",
                p,
                p.ok,
                self.busy,
                false,
                cx,
                |this, cx| this.run_verb(Verb::StartAll, cx),
            ))
            .child(self.button(
                "btn-stop-all",
                "Stop both",
                p,
                p.bad,
                self.busy,
                false,
                cx,
                |this, cx| this.run_verb(Verb::StopAll, cx),
            ))
            .child(self.button(
                "btn-restart-all",
                "Restart both",
                p,
                p.warn,
                self.busy,
                false,
                cx,
                |this, cx| this.run_verb(Verb::RestartAll, cx),
            ))
            .child(self.button(
                "btn-set-enabled",
                if enabled { "Disable at login" } else { "Enable at login" },
                p,
                p.accent,
                self.busy,
                false,
                cx,
                move |this, cx| this.run_verb(Verb::SetEnabled(!enabled), cx),
            ))
    }

    fn ingress_line(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let published = matches!(self.ingress, PublicIngress::Served);
        div()
            .flex()
            .items_center()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .text_color(if published { p.ok } else { p.warn })
                    .child(format!("ingress: {}", self.ingress.label())),
            )
            .child(self.copyable_url("copy-ingress-url", p, cx))
            .child(self.copied_label(CopyTarget::McpUrl, p))
    }

    fn pin_band(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.pin.is_some();
        let remaining = self.pin_last_remaining.unwrap_or(0);

        let body: gpui::AnyElement = if let Some(pin) = &self.pin {
            let copied = self.is_copied(CopyTarget::Pin);
            div()
                .id("copy-pin")
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .text_color(if copied { p.ok } else { p.warn })
                .hover(|s| s.text_color(p.text))
                .on_click(cx.listener(|this, _, _, cx| this.copy_target(CopyTarget::Pin, cx)))
                .child(
                    div()
                        .text_lg()
                        .child(SharedString::from(pin.as_str().to_string())),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if copied { p.ok } else { p.muted })
                        .child(if copied { "Copied" } else { "click to copy" }),
                )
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
                        "btn-pin-reveal",
                        if visible { "Hide" } else { "Reveal" },
                        p,
                        p.warn,
                        false,
                        false,
                        cx,
                        |this, cx| this.reload_pin(cx),
                    )),
            )
    }

    fn link(
        &self,
        id: &'static str,
        label: &'static str,
        url: &'static str,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .cursor_pointer()
            .text_xs()
            .text_color(p.accent)
            .hover(|s| s.text_color(p.text))
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
            .child(label)
    }

    fn copyable_command(
        &self,
        id: &'static str,
        target: CopyTarget,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let copied = self.is_copied(target);
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(p.log_bg)
            .border_1()
            .border_color(if copied { p.ok } else { p.border })
            .cursor_pointer()
            .hover(|s| s.border_color(p.accent))
            .on_click(cx.listener(move |this, _, _, cx| this.copy_target(target, cx)))
            .child(
                div()
                    .text_xs()
                    .text_color(p.accent)
                    .child(SharedString::from(target.text().unwrap_or_default())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if copied { p.ok } else { p.muted })
                    .child(if copied { "Copied" } else { "click to copy" }),
            )
    }

    fn connect_banner(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let healthy_units = self
            .rows()
            .iter()
            .filter(|r| r.state.running() && r.health.is_ok())
            .count();
        let published = matches!(self.ingress, PublicIngress::Served);
        let healthy = healthy_units == 2 && published;
        let message = if healthy {
            "Gateway is healthy and the public ingress is published.".to_string()
        } else {
            format!(
                "Gateway not ready: {healthy_units}/2 units healthy · ingress: {}",
                self.ingress.label()
            )
        };
        let tone = if healthy { p.ok } else { p.warn };

        let row = div()
            .flex()
            .items_center()
            .gap_3()
            .p_3()
            .rounded_md()
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(div().size_2().rounded_full().bg(tone))
                    .child(
                        div()
                            .text_xs()
                            .text_color(tone)
                            .whitespace_normal()
                            .child(message),
                    ),
            );
        if healthy {
            row
        } else {
            row.child(self.button(
                "btn-connect-go-status",
                "Go to Status",
                p,
                p.warn,
                false,
                false,
                cx,
                |this, cx| this.set_page(Page::Status, cx),
            ))
        }
    }

    fn connect_page(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let card = |title: &'static str, p: &Palette| {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(title),
                )
        };
        let paragraph = |text: &'static str, p: &Palette| {
            div()
                .text_xs()
                .text_color(p.muted)
                .whitespace_normal()
                .child(text)
        };

        let noop_scroll: scrollbar::ScrollCallback = Rc::new(|_, _| {});
        let scrollbar = scrollbar::vertical(
            "connect-scrollbar",
            &self.connect_scroll,
            p.muted,
            p.accent,
            noop_scroll,
        );

        let url_card = card("MCP server URL", p)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .text_base()
                    .child(self.copyable_url("copy-connect-url", p, cx))
                    .child(self.copied_label(CopyTarget::McpUrl, p)),
            )
            .child(paragraph(
                "Use this exact URL in Gemini's “Add a custom app” dialog. Click it to copy.",
                p,
            ));

        let publish_card = card("1. Publish the public ingress", p)
            .child(paragraph(
                "One-time in the Tailscale admin console, enable Serve (and Funnel if you want it reachable from outside your tailnet).",
                p,
            ))
            .child(self.link(
                "link-tailscale-admin",
                "Open the Tailscale admin console",
                TAILSCALE_ADMIN_URL,
                p,
                cx,
            ))
            .child(paragraph("Publish the OAuth front on this machine:", p))
            .child(self.copyable_command(
                "copy-serve-cmd",
                CopyTarget::ServeCmd,
                p,
                cx,
            ))
            .child(paragraph("Or, for the public internet:", p))
            .child(self.copyable_command(
                "copy-funnel-cmd",
                CopyTarget::FunnelCmd,
                p,
                cx,
            ))
            .child(paragraph(
                "This panel reports the ingress state but does not change it.",
                p,
            ));

        let gemini_card = card("2. Add the custom app in Gemini", p)
            .child(paragraph(
                "On a computer open gemini.google.com → Settings → Connected Apps (or Personal Intelligence → Connected Apps) → Custom apps → Add a custom app.",
                p,
            ))
            .child(self.link(
                "link-gemini",
                "Open gemini.google.com",
                GEMINI_URL,
                p,
                cx,
            ))
            .child(paragraph("Paste the MCP server URL above as the app URL.", p));

        let pin_card = card("3. Approve with the PIN", p)
            .child(paragraph(
                "Gemini opens a consent page. Read it, then enter the approval PIN from ~/mcp-gateway/secrets/approve-pin. Five wrong attempts in 10 minutes lock consent for 10 minutes.",
                p,
            ))
            .child(paragraph(
                "The PIN is never shown automatically. Reveal it on the Status page; it hides again after 30 s.",
                p,
            ))
            .child(self.button(
                "btn-connect-pin-status",
                "Go to Status to reveal the PIN",
                p,
                p.accent,
                false,
                false,
                cx,
                |this, cx| this.set_page(Page::Status, cx),
            ));

        let chat_card = card("4. Use the app in a chat", p)
            .child(paragraph("In a Gemini chat, type @ and pick the app.", p))
            .child(paragraph(
                "Custom apps are currently limited to US, 18+, personal Google accounts, English, and History on. If the menu is missing, that is Google's gate, not this server.",
                p,
            ));

        let access_card = card("What Gemini can access", p)
            .child(paragraph(
                "Shell tools run commands and read/write files as cydnirn on this computer. Browser tools drive a separate, isolated Chrome profile that never inherits your logged-in sessions.",
                p,
            ))
            .child(paragraph(
                "Gemini's own confirmations are a convenience, not a security boundary — the approval PIN and revocation are.",
                p,
            ));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap_3()
            .child(self.connect_banner(p, cx))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_hidden()
                    .child(
                        div()
                            .id("connect-scroller")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.connect_scroll)
                            .gap_3()
                            .pr_4()
                            .pb_2()
                            .child(url_card)
                            .child(publish_card)
                            .child(gemini_card)
                            .child(pin_card)
                            .child(chat_card)
                            .child(access_card),
                    )
                    .child(scrollbar),
            )
    }

    fn log_pane(&self, p: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.logs.len();
        let visible: Vec<&LogEntry> = self
            .logs
            .iter()
            .filter(|entry| self.log_filter.matches(entry.source))
            .collect();
        let visible_count = visible.len();
        let on_user_scroll: scrollbar::ScrollCallback = {
            let listener = cx.listener(|this, _: &(), _window, cx| this.sync_log_follow(cx));
            Rc::new(move |window, cx| listener(&(), window, cx))
        };
        let log_scrollbar = scrollbar::vertical(
            "log-scrollbar",
            &self.log_scroll,
            p.muted,
            p.accent,
            on_user_scroll,
        );

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child("journalctl --user -f"),
                            )
                            .child(self.button(
                                "btn-log-filter-all",
                                LogFilter::All.label(),
                                p,
                                p.accent,
                                false,
                                self.log_filter == LogFilter::All,
                                cx,
                                |this, cx| this.set_log_filter(LogFilter::All, cx),
                            ))
                            .child(self.button(
                                "btn-log-filter-super",
                                LogFilter::Super.label(),
                                p,
                                p.accent,
                                false,
                                self.log_filter == LogFilter::Super,
                                cx,
                                |this, cx| this.set_log_filter(LogFilter::Super, cx),
                            ))
                            .child(self.button(
                                "btn-log-filter-front",
                                LogFilter::Front.label(),
                                p,
                                p.accent,
                                false,
                                self.log_filter == LogFilter::Front,
                                cx,
                                |this, cx| this.set_log_filter(LogFilter::Front, cx),
                            ))
                            .child(self.button(
                                "btn-log-follow",
                                if self.log_follow {
                                    "Follow: on"
                                } else {
                                    "Follow: paused"
                                },
                                p,
                                p.accent,
                                false,
                                self.log_follow,
                                cx,
                                |this, cx| this.toggle_log_follow(cx),
                            ))
                            .child(self.button(
                                "btn-log-clear",
                                "Clear",
                                p,
                                p.muted,
                                false,
                                false,
                                cx,
                                |this, cx| this.clear_logs(cx),
                            )),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.muted)
                            .child(format!("{visible_count}/{count} lines")),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.0))
                    .p_2()
                    .pr_3()
                    .rounded_md()
                    .bg(p.log_bg)
                    .border_1()
                    .border_color(p.border)
                    .overflow_hidden()
                    .child(
                        // `.id()` promotes a Div to Stateful, which is what makes
                        // `overflow_y_scroll` and `track_scroll` available: both
                        // live on StatefulInteractiveElement, not on Div. The
                        // min-height chain keeps the viewport bounded so Taffy
                        // shrinks it instead of growing past the window.
                        div()
                            .id("log-scroller")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h(px(0.0))
                            .min_w(px(0.0))
                            .w_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.log_scroll)
                            .on_scroll(cx.listener(
                                |this, _event: &gpui::ScrollEvent, _window, cx| {
                                    this.sync_log_follow(cx);
                                },
                            ))
                            .children(visible.into_iter().map(|entry| {
                                let tag_color = match entry.source {
                                    LogSource::Super => p.accent,
                                    LogSource::Front => p.ok,
                                };
                                div()
                                    .flex()
                                    .items_start()
                                    .gap_1()
                                    .w_full()
                                    .text_xs()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_color(tag_color)
                                            .child(SharedString::from(entry.source.tag())),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .whitespace_normal()
                                            .text_color(p.muted)
                                            .child(entry.line.clone()),
                                    )
                                    .into_any_element()
                            })),
                    )
                    .child(log_scrollbar),
            )
    }
}

/// Gather one observation. Health probes run concurrently with D-Bus reads, and
/// every call is bounded by a timeout so a wedged bus cannot stall the refresh.
async fn build_snapshot(sd: &mut Option<Systemd>) -> Snapshot {
    let probes = async {
        let (super_health, front_health, ingress) = tokio::join!(
            health::gateway_async(),
            health::front_async(),
            health::public_ingress_async()
        );
        (super_health, front_health, ingress)
    };

    let units = async {
        if sd.is_none() {
            match tokio::time::timeout(Duration::from_secs(3), Systemd::connect()).await {
                Ok(Ok(conn)) => *sd = Some(conn),
                Ok(Err(e)) => {
                    return (
                        UnitState::default(),
                        UnitState::default(),
                        Some(format!("systemd: {e}")),
                    );
                }
                Err(_) => {
                    return (
                        UnitState::default(),
                        UnitState::default(),
                        Some("systemd connection timed out".into()),
                    );
                }
            }
        }

        let result = {
            let Some(conn) = sd.as_ref() else {
                return (
                    UnitState::default(),
                    UnitState::default(),
                    Some("systemd unavailable".into()),
                );
            };
            tokio::time::timeout(Duration::from_secs(3), async {
                tokio::join!(conn.state(systemd::SUPER), conn.state(systemd::FRONT))
            })
            .await
        };

        match result {
            Ok((super_state, front_state)) => {
                if super_state.active.is_empty() && front_state.active.is_empty() {
                    *sd = None;
                    (
                        UnitState::default(),
                        UnitState::default(),
                        Some("systemd connection lost — reconnecting".into()),
                    )
                } else {
                    (super_state, front_state, None)
                }
            }
            Err(_) => {
                *sd = None;
                (
                    UnitState::default(),
                    UnitState::default(),
                    Some("systemd did not answer — reconnecting".into()),
                )
            }
        }
    };

    let ((super_health, front_health, ingress), (super_state, front_state, dbus_error)) =
        tokio::join!(probes, units);
    Snapshot {
        super_state,
        front_state,
        super_health,
        front_health,
        ingress,
        dbus_error,
    }
}

/// Convert a verb result into the status line notice.
fn verb_notice(verb: Verb, outcome: Result<ActionOutcome, String>) -> VerbNotice {
    match outcome {
        Ok(outcome) if outcome.is_warning => VerbNotice::warning(outcome.note),
        Ok(outcome) => VerbNotice::info(outcome.note),
        Err(e) => VerbNotice::error(format!("{}: {e}", verb.label())),
    }
}

fn should_clear_notice(
    notice: &VerbNotice,
    dbus_error: Option<&str>,
    super_state: &UnitState,
    front_state: &UnitState,
    super_health: &Health,
    front_health: &Health,
) -> bool {
    match notice.kind {
        NoticeKind::Info => {
            dbus_error.is_some() || super_state.failed() || front_state.failed()
        }
        NoticeKind::Warning => {
            notice.message == WARN_SUPER_DOWN
                && super_state.running()
                && front_state.running()
                && super_health.is_ok()
                && front_health.is_ok()
        }
        NoticeKind::Error => false,
    }
}

/// Pick what the status line should say: a preserved verb outcome wins, then a
/// D-Bus problem, then the plain unit summary.
fn resolve_status(
    verb_notice: Option<&VerbNotice>,
    dbus_error: Option<&str>,
    super_state: &UnitState,
    front_state: &UnitState,
    super_health: &Health,
    front_health: &Health,
) -> VerbNotice {
    if let Some(notice) = verb_notice
        && !should_clear_notice(
            notice,
            dbus_error,
            super_state,
            front_state,
            super_health,
            front_health,
        )
    {
        return notice.clone();
    }
    if let Some(err) = dbus_error {
        return VerbNotice::error(format!("systemd unavailable: {err}"));
    }
    let message = if super_state.running() && front_state.running() {
        "both units up"
    } else if super_state.failed() || front_state.failed() {
        "a unit failed — see the log below"
    } else {
        "stopped"
    };
    VerbNotice::info(message)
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

    /// Success note for verbs that do not get one from `toggle_unit_safe`.
    fn success_outcome(self) -> ActionOutcome {
        match self {
            Verb::StartAll => ActionOutcome {
                note: "started supergateway first, then oauth-front".into(),
                is_warning: false,
            },
            Verb::StopAll => ActionOutcome {
                note: "stopped oauth-front, then supergateway".into(),
                is_warning: false,
            },
            Verb::RestartAll => ActionOutcome {
                note: "restarted supergateway first, then oauth-front".into(),
                is_warning: false,
            },
            Verb::ToggleUnit(unit) => ActionOutcome {
                note: format!("toggled {unit}"),
                is_warning: false,
            },
            Verb::RestartUnit(unit) => ActionOutcome {
                note: format!("restarted {unit}"),
                is_warning: false,
            },
            Verb::SetEnabled(true) => ActionOutcome {
                note: "enabled both units at login".into(),
                is_warning: false,
            },
            Verb::SetEnabled(false) => ActionOutcome {
                note: "disabled both units at login".into(),
                is_warning: false,
            },
        }
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.mode.palette();
        let super_row = self.supergateway.clone();
        let front_row = self.oauth_front.clone();
        let titlebar = crate::titlebar::render(w, &p, self.titlebar_drag.clone());
        let resize_zones = crate::titlebar::resize_zones(w);

        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .gap_3()
            .p_4()
            .child(self.header(&p, cx));
        let body = match self.page {
            Page::Status => body
                .child(
                    div()
                        .flex()
                        .gap_3()
                        .child(div().flex_1().child(self.unit_card(&super_row, &p, cx)))
                        .child(div().flex_1().child(self.unit_card(&front_row, &p, cx))),
                )
                .child(self.actions(&p, cx))
                .child(self.ingress_line(&p, cx))
                .child(self.pin_band(&p, cx))
                .child(self.log_pane(&p, cx)),
            Page::Connect => body.child(self.connect_page(&p, cx)),
        };

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .text_color(p.text)
            .child(titlebar)
            .child(body)
            .children(resize_zones)
    }
}

/// Small helper so the header can show "n of m" without a mutable counter.
trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}
impl<T> Pipe for T {}

#[cfg(test)]
mod tests {
    use super::*;

    fn running_state() -> UnitState {
        UnitState {
            active: "active".into(),
            sub: "running".into(),
            enabled: true,
            ..Default::default()
        }
    }

    fn stopped_state() -> UnitState {
        UnitState {
            active: "inactive".into(),
            sub: "dead".into(),
            enabled: true,
            ..Default::default()
        }
    }

    fn failed_state() -> UnitState {
        UnitState {
            active: "failed".into(),
            sub: "failed".into(),
            enabled: true,
            exit_status: 1,
            result: "exit-code".into(),
        }
    }

    #[test]
    fn copy_targets_hold_the_exact_expected_strings() {
        assert_eq!(
            CopyTarget::McpUrl.text(),
            Some("https://makoto.tail6f7724.ts.net/mcp")
        );
        assert_eq!(
            CopyTarget::ServeCmd.text(),
            Some("tailscale serve --bg --https=443 http://127.0.0.1:8443")
        );
        assert_eq!(
            CopyTarget::FunnelCmd.text(),
            Some("tailscale funnel --bg --https=443 http://127.0.0.1:8443")
        );
        assert_eq!(CopyTarget::Pin.text(), None);
    }

    #[test]
    fn log_filter_matches_sources() {
        assert!(LogFilter::All.matches(LogSource::Super));
        assert!(LogFilter::All.matches(LogSource::Front));
        assert!(LogFilter::Super.matches(LogSource::Super));
        assert!(!LogFilter::Super.matches(LogSource::Front));
        assert!(LogFilter::Front.matches(LogSource::Front));
        assert!(!LogFilter::Front.matches(LogSource::Super));
    }

    #[test]
    fn verb_notice_preserves_warning_text_and_kind() {
        let done = VerbDone {
            verb: Verb::ToggleUnit(systemd::SUPER),
            outcome: Ok(ActionOutcome {
                note: WARN_SUPER_DOWN.into(),
                is_warning: true,
            }),
        };
        let notice = verb_notice(done.verb, done.outcome);
        assert_eq!(notice.kind, NoticeKind::Warning);
        assert_eq!(notice.message, WARN_SUPER_DOWN);
    }

    #[test]
    fn verb_notice_labels_errors() {
        let notice = verb_notice(
            Verb::RestartUnit(systemd::FRONT),
            Err("bus unavailable".into()),
        );
        assert_eq!(notice.kind, NoticeKind::Error);
        assert_eq!(notice.message, "restart: bus unavailable");
    }

    #[test]
    fn snapshot_refresh_does_not_overwrite_verb_warning() {
        let notice = VerbNotice::warning(WARN_SUPER_DOWN);
        let status = resolve_status(
            Some(&notice),
            None,
            &stopped_state(),
            &running_state(),
            &Health::Down,
            &Health::Ok,
        );
        assert_eq!(status, notice);
    }

    #[test]
    fn super_down_warning_clears_once_pair_is_healthy() {
        let notice = VerbNotice::warning(WARN_SUPER_DOWN);
        let status = resolve_status(
            Some(&notice),
            None,
            &running_state(),
            &running_state(),
            &Health::Ok,
            &Health::Ok,
        );
        assert_eq!(status, VerbNotice::info("both units up"));
        assert!(should_clear_notice(
            &notice,
            None,
            &running_state(),
            &running_state(),
            &Health::Ok,
            &Health::Ok,
        ));
        // Degraded health keeps the warning visible.
        assert!(!should_clear_notice(
            &notice,
            None,
            &running_state(),
            &running_state(),
            &Health::Down,
            &Health::Ok,
        ));
    }

    #[test]
    fn info_notice_does_not_mask_unit_failure_or_dbus_error() {
        let info = VerbNotice::info("started supergateway first, then oauth-front");
        let failed = resolve_status(
            Some(&info),
            None,
            &failed_state(),
            &running_state(),
            &Health::Down,
            &Health::Ok,
        );
        assert_eq!(failed, VerbNotice::info("a unit failed — see the log below"));

        let bus_err = resolve_status(
            Some(&info),
            Some("bus gone"),
            &running_state(),
            &running_state(),
            &Health::Ok,
            &Health::Ok,
        );
        assert_eq!(bus_err.kind, NoticeKind::Error);
        assert!(bus_err.message.contains("systemd unavailable"));
    }

    #[test]
    fn dbus_error_wins_over_summary_but_not_verb_notice() {
        let with_error = resolve_status(
            None,
            Some("connection lost"),
            &stopped_state(),
            &stopped_state(),
            &Health::Down,
            &Health::Down,
        );
        assert_eq!(with_error.kind, NoticeKind::Error);
        assert!(with_error.message.contains("systemd unavailable"));

        let notice = VerbNotice::error("toggle: denied");
        let preserved = resolve_status(
            Some(&notice),
            Some("connection lost"),
            &stopped_state(),
            &stopped_state(),
            &Health::Down,
            &Health::Down,
        );
        assert_eq!(preserved, notice);
    }

    #[test]
    fn normal_summary_reflects_failed_and_stopped_states() {
        let failed = resolve_status(
            None,
            None,
            &failed_state(),
            &stopped_state(),
            &Health::Down,
            &Health::Down,
        );
        assert_eq!(failed, VerbNotice::info("a unit failed — see the log below"));

        let stopped = resolve_status(
            None,
            None,
            &stopped_state(),
            &stopped_state(),
            &Health::Down,
            &Health::Down,
        );
        assert_eq!(stopped, VerbNotice::info("stopped"));
    }
}
