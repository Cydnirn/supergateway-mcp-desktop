//! Desktop control panel for this machine's MCP gateway.
//!
//! Starts, stops and explains two systemd user units:
//!   supergateway.service  — the MCP server (127.0.0.1:8080)
//!   oauth-front.service   — the OAuth 2.1 front door (127.0.0.1:8443)
//!
//! Built against gpui 0.3.0 on stable Rust (see rust-toolchain.toml).

mod health;
mod scrollbar;
mod secrets;
mod systemd;
mod theme;
mod titlebar;
mod ui;

use gpui::{
    App, AppContext, Bounds, QuitMode, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};
use gpui_platform::application;

fn main() {
    // One runtime for D-Bus, journal streaming and probes. It outlives the window
    // so a paint never waits on I/O.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    let handle = rt.handle().clone();

    // The window builder closure must be 'static, so it owns its own copy of the
    // handle rather than borrowing the outer variable.
    let build_handle = handle.clone();
    application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            let bounds = Bounds::centered(None, size(px(880.0), px(720.0)), cx);
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(720.0), px(560.0))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("MCP Gateway".into()),
                        ..Default::default()
                    }),
                    app_id: Some("supergateway-mcp-desktop".into()),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| ui::Panel::new(window, cx, build_handle.clone()))
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = open.await {
                    eprintln!("supergateway-mcp-desktop: failed to open window: {err:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
    // On Linux `run()` returns when the event loop exits; stop background Tokio
    // tasks and `journalctl` children (spawned with `kill_on_drop`) cleanly.
    rt.shutdown_timeout(std::time::Duration::from_millis(500));
}
