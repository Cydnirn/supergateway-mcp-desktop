//! Client-side window chrome for GNOME Wayland.
//!
//! gpui asks for server-side decorations by default, but Mutter does not
//! implement `zxdg_decoration_manager_v1`, so gpui falls back to client-side
//! decorations and paints nothing. When the window is actually client-decorated
//! we draw a 36 px title strip: drag/move, double-click maximize/restore,
//! right-click window menu, the three window control buttons, and invisible
//! edge/corner hit zones that hand resizing to the compositor.
//!
//! Under server-side decorations (X11 with a window manager) this renders
//! empty elements so the native titlebar and WM resize border are not
//! duplicated.

use gpui::prelude::*;
use gpui::{
    AnyElement, App, CursorStyle, Decorations, Entity, FontWeight, MouseButton, ResizeEdge, Tiling,
    Window, WindowControlArea, div, px,
};

use crate::theme::Palette;

const TITLE: &str = "MCP Gateway";
const BAR_HEIGHT: f32 = 36.0;
const BUTTON_WIDTH: f32 = 46.0;
const RESIZE_EDGE: f32 = 6.0;
const RESIZE_CORNER: f32 = 12.0;

/// Glyph for the maximize button: a single square when restored, two overlapping
/// squares when maximized.
fn maximize_glyph(maximized: bool) -> &'static str {
    if maximized { "❐" } else { "□" }
}

/// Whether an edge/corner can start a resize given the window's tiling state.
fn edge_live(edge: ResizeEdge, tiling: Tiling, maximized: bool) -> bool {
    if maximized {
        return false;
    }
    let (top, bottom, left, right) = match edge {
        ResizeEdge::Top => (true, false, false, false),
        ResizeEdge::Bottom => (false, true, false, false),
        ResizeEdge::Left => (false, false, true, false),
        ResizeEdge::Right => (false, false, false, true),
        ResizeEdge::TopLeft => (true, false, true, false),
        ResizeEdge::TopRight => (true, false, false, true),
        ResizeEdge::BottomLeft => (false, true, true, false),
        ResizeEdge::BottomRight => (false, true, false, true),
    };
    !(top && tiling.top || bottom && tiling.bottom || left && tiling.left || right && tiling.right)
}

/// Render the title strip, or an empty element when the window uses native
/// server-side decorations.
pub fn render(window: &mut Window, cx: &mut App, p: &Palette) -> AnyElement {
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return div().into_any_element();
    }

    let controls = window.window_controls();
    let maximized = window.is_maximized();
    let drag_armed: Entity<bool> =
        window.use_keyed_state("titlebar-drag-armed", cx, |_, _| false);

    let drag_area = div()
        .id("titlebar-drag")
        .window_control_area(WindowControlArea::Drag)
        .flex()
        .items_center()
        .flex_1()
        .h_full()
        .pl_3()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text)
                .child(TITLE),
        )
        .on_mouse_down(MouseButton::Left, {
            let armed = drag_armed.clone();
            move |_, _, cx| {
                armed.update(cx, |armed, _| *armed = true);
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let armed = drag_armed.clone();
            move |_, _, cx| {
                armed.update(cx, |armed, _| *armed = false);
            }
        })
        .on_mouse_down_out({
            let armed = drag_armed.clone();
            move |_, _, cx| {
                armed.update(cx, |armed, _| *armed = false);
            }
        })
        .on_mouse_move({
            let armed = drag_armed.clone();
            move |_, window, cx| {
                if armed.update(cx, |armed, _| std::mem::replace(armed, false)) {
                    window.start_window_move();
                }
            }
        })
        .on_click(move |event, window, cx| {
            drag_armed.update(cx, |armed, _| *armed = false);
            if event.click_count() == 2 {
                window.zoom_window();
            }
        })
        .when(controls.window_menu, |el| {
            el.on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position)
            })
        });

    let bar = div()
        .id("titlebar")
        .flex()
        .items_center()
        .w_full()
        .h(px(BAR_HEIGHT))
        .flex_shrink_0()
        .bg(p.surface)
        .border_b_1()
        .border_color(p.border)
        .child(drag_area)
        .when(controls.minimize, |bar| {
            bar.child(control_button(
                "titlebar-min",
                "─",
                p,
                WindowControlArea::Min,
                |window| window.minimize_window(),
            ))
        })
        .when(controls.maximize, |bar| {
            bar.child(control_button(
                "titlebar-max",
                maximize_glyph(maximized),
                p,
                WindowControlArea::Max,
                |window| window.zoom_window(),
            ))
        })
        // Close is always supported; there is no `close` flag on WindowControls.
        .child(close_button(p));

    bar.into_any_element()
}

/// Invisible edge/corner hit zones for client-side resizing. Empty under
/// server-side decorations, on maximized windows, and on tiled sides.
pub fn resize_zones(window: &Window) -> Vec<AnyElement> {
    let mut zones = Vec::new();
    if !window.is_resizable() {
        return zones;
    }
    let Decorations::Client { tiling } = window.window_decorations() else {
        return zones;
    };
    let maximized = window.is_maximized();
    let live = |edge| edge_live(edge, tiling, maximized);
    let edge = px(RESIZE_EDGE);
    let corner = px(RESIZE_CORNER);

    if live(ResizeEdge::Top) {
        zones.push(
            resize_zone("resize-top", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                .top(px(0.0))
                .left(corner)
                .right(corner)
                .h(edge)
                .into_any_element(),
        );
    }
    if live(ResizeEdge::Bottom) {
        zones.push(
            resize_zone(
                "resize-bottom",
                ResizeEdge::Bottom,
                CursorStyle::ResizeUpDown,
            )
            .bottom(px(0.0))
            .left(corner)
            .right(corner)
            .h(edge)
            .into_any_element(),
        );
    }
    if live(ResizeEdge::Left) {
        zones.push(
            resize_zone("resize-left", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                .left(px(0.0))
                .top(corner)
                .bottom(corner)
                .w(edge)
                .into_any_element(),
        );
    }
    if live(ResizeEdge::Right) {
        zones.push(
            resize_zone(
                "resize-right",
                ResizeEdge::Right,
                CursorStyle::ResizeLeftRight,
            )
            .right(px(0.0))
            .top(corner)
            .bottom(corner)
            .w(edge)
            .into_any_element(),
        );
    }
    if live(ResizeEdge::TopLeft) {
        zones.push(
            resize_zone(
                "resize-top-left",
                ResizeEdge::TopLeft,
                CursorStyle::ResizeUpLeftDownRight,
            )
            .top(px(0.0))
            .left(px(0.0))
            .w(corner)
            .h(corner)
            .into_any_element(),
        );
    }
    if live(ResizeEdge::TopRight) {
        zones.push(
            resize_zone(
                "resize-top-right",
                ResizeEdge::TopRight,
                CursorStyle::ResizeUpRightDownLeft,
            )
            .top(px(0.0))
            .right(px(0.0))
            .w(corner)
            .h(corner)
            .into_any_element(),
        );
    }
    if live(ResizeEdge::BottomLeft) {
        zones.push(
            resize_zone(
                "resize-bottom-left",
                ResizeEdge::BottomLeft,
                CursorStyle::ResizeUpRightDownLeft,
            )
            .bottom(px(0.0))
            .left(px(0.0))
            .w(corner)
            .h(corner)
            .into_any_element(),
        );
    }
    if live(ResizeEdge::BottomRight) {
        zones.push(
            resize_zone(
                "resize-bottom-right",
                ResizeEdge::BottomRight,
                CursorStyle::ResizeUpLeftDownRight,
            )
            .bottom(px(0.0))
            .right(px(0.0))
            .w(corner)
            .h(corner)
            .into_any_element(),
        );
    }
    zones
}

fn resize_zone(id: &'static str, edge: ResizeEdge, cursor: CursorStyle) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .occlude()
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.start_window_resize(edge);
            cx.stop_propagation();
        })
}

fn control_button(
    id: &'static str,
    glyph: &'static str,
    p: &Palette,
    area: WindowControlArea,
    action: impl Fn(&mut Window) + 'static,
) -> impl IntoElement {
    button_base(id, glyph, p, area)
        .hover(|s| s.bg(p.border).text_color(p.text))
        .on_click(move |_, window, _| action(window))
}

fn close_button(p: &Palette) -> impl IntoElement {
    button_base("titlebar-close", "✕", p, WindowControlArea::Close)
        .hover(|s| s.bg(p.bad).text_color(p.bg))
        .on_click(|_, window, _| window.remove_window())
}

fn button_base(
    id: &'static str,
    glyph: &'static str,
    p: &Palette,
    area: WindowControlArea,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .window_control_area(area)
        .flex()
        .items_center()
        .justify_center()
        .w(px(BUTTON_WIDTH))
        .h_full()
        .text_sm()
        .text_color(p.muted)
        .cursor_pointer()
        .child(glyph)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximize_glyph_reflects_state() {
        assert_ne!(maximize_glyph(false), maximize_glyph(true));
    }

    #[test]
    fn all_edges_live_when_not_tiled() {
        let tiling = Tiling::default();
        for edge in [
            ResizeEdge::Top,
            ResizeEdge::Bottom,
            ResizeEdge::Left,
            ResizeEdge::Right,
            ResizeEdge::TopLeft,
            ResizeEdge::TopRight,
            ResizeEdge::BottomLeft,
            ResizeEdge::BottomRight,
        ] {
            assert!(edge_live(edge, tiling, false));
        }
    }

    #[test]
    fn tiled_sides_disable_their_edges_and_corners() {
        let tiling = Tiling {
            top: true,
            left: false,
            right: false,
            bottom: false,
        };
        assert!(!edge_live(ResizeEdge::Top, tiling, false));
        assert!(!edge_live(ResizeEdge::TopLeft, tiling, false));
        assert!(!edge_live(ResizeEdge::TopRight, tiling, false));
        assert!(edge_live(ResizeEdge::Bottom, tiling, false));
        assert!(edge_live(ResizeEdge::BottomLeft, tiling, false));
        assert!(edge_live(ResizeEdge::Left, tiling, false));
    }

    #[test]
    fn maximized_disables_every_edge() {
        let tiling = Tiling::default();
        assert!(!edge_live(ResizeEdge::Top, tiling, true));
        assert!(!edge_live(ResizeEdge::Bottom, tiling, true));
        assert!(!edge_live(ResizeEdge::Left, tiling, true));
        assert!(!edge_live(ResizeEdge::Right, tiling, true));
        assert!(!edge_live(ResizeEdge::TopLeft, tiling, true));
        assert!(!edge_live(ResizeEdge::BottomRight, tiling, true));
    }
}
