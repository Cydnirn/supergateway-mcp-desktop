//! A vertical scrollbar overlay for scrollable panes.
//!
//! gpui 0.3.0 scrolls with the wheel/trackpad but paints no scrollbar of its
//! own, so the log pane draws a thin draggable thumb over its right edge.

use std::rc::Rc;

use gpui::{
    App, Bounds, Entity, ListState, MouseButton, Pixels, Rgba, ScrollHandle, Window, canvas, div,
    fill, point, prelude::*, px, size,
};

/// Width of the strip that receives scrollbar presses.
const TRACK_WIDTH: Pixels = px(10.0);
/// Width of the painted thumb.
const THUMB_WIDTH: Pixels = px(4.0);
/// Gap between the thumb and the track's right edge.
const THUMB_INSET: Pixels = px(3.0);
/// A thumb never gets shorter than this, however long the content is.
const MIN_THUMB: Pixels = px(24.0);
/// Vertical inset matching the log frame's padding.
const TRACK_VERTICAL_INSET: Pixels = px(8.0);
/// Horizontal inset keeping the track inside the log frame border.
const TRACK_RIGHT_INSET: Pixels = px(2.0);

/// Callback fired after a user scroll interaction changes the handle.
pub type ScrollCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// The scroll offsets the overlay reads and writes. Implemented for both
/// `ScrollHandle` (`track_scroll` containers) and `ListState` (virtualized lists).
pub trait ScrollTarget: Clone + 'static {
    fn offset_y(&self) -> Pixels;
    fn max_offset_y(&self) -> Pixels;
    fn set_offset_y(&self, y: Pixels);
}

impl ScrollTarget for ScrollHandle {
    fn offset_y(&self) -> Pixels {
        self.offset().y
    }

    fn max_offset_y(&self) -> Pixels {
        self.max_offset().y
    }

    fn set_offset_y(&self, y: Pixels) {
        self.set_offset(point(px(0.0), y));
    }
}

impl ScrollTarget for ListState {
    fn offset_y(&self) -> Pixels {
        self.scroll_px_offset_for_scrollbar().y
    }

    fn max_offset_y(&self) -> Pixels {
        self.max_offset_for_scrollbar().y
    }

    fn set_offset_y(&self, y: Pixels) {
        self.set_offset_from_scrollbar(point(px(0.0), y));
    }
}

fn thumb_height(viewport: f32, max: f32) -> f32 {
    let content = viewport + max;
    if content <= 0.0 {
        return viewport;
    }
    let height = viewport * viewport / content;
    height.max(MIN_THUMB.as_f32()).min(viewport)
}

/// Thumb rectangle in window coordinates, or `None` when the content fits.
///
/// `offset` is gpui's scroll offset (zero at the top, negative when scrolled
/// down) and `max` is the positive scroll range from `ScrollHandle`.
fn thumb_bounds(track: Bounds<Pixels>, offset: Pixels, max: Pixels) -> Option<Bounds<Pixels>> {
    let viewport = track.size.height.as_f32();
    let max = max.as_f32();
    if max <= 0.0 || viewport <= 0.0 {
        return None;
    }
    let height = thumb_height(viewport, max);
    let travel = viewport - height;
    let progress = (-offset.as_f32() / max).clamp(0.0, 1.0);
    let top = track.top().as_f32() + progress * travel;
    let left = track.right().as_f32() - THUMB_INSET.as_f32() - THUMB_WIDTH.as_f32();
    Some(Bounds::new(
        point(px(left), px(top)),
        size(THUMB_WIDTH, px(height)),
    ))
}

/// Scroll offset for a pointer dragged to `pointer_y`, given the pointer grab
/// offset inside the thumb. Returns a non-positive gpui scroll offset.
fn offset_for_drag(viewport: f32, track_top: f32, pointer_y: f32, grab: f32, max: f32) -> f32 {
    if max <= 0.0 || viewport <= 0.0 {
        return 0.0;
    }
    let height = thumb_height(viewport, max);
    let travel = viewport - height;
    if travel <= 0.0 {
        return 0.0;
    }
    let top = (pointer_y - track_top - grab).clamp(0.0, travel);
    -(top / travel) * max
}

#[derive(Clone, Copy)]
struct Drag {
    /// Track bounds recorded during prepaint.
    track: Option<Bounds<Pixels>>,
    /// Pointer y minus the thumb's top when the drag started.
    grab: f32,
    active: bool,
}

impl Default for Drag {
    fn default() -> Self {
        Self {
            track: None,
            grab: 0.0,
            active: false,
        }
    }
}

fn drag_to<T: ScrollTarget>(target: &T, track: Bounds<Pixels>, pointer_y: Pixels, grab: f32) {
    let max = target.max_offset_y();
    let offset = offset_for_drag(
        track.size.height.as_f32(),
        track.top().as_f32(),
        pointer_y.as_f32(),
        grab,
        max.as_f32(),
    );
    target.set_offset_y(px(offset));
}

/// Render the draggable vertical scrollbar overlay in the right edge of its
/// (relative-positioned) parent. `on_user_scroll` runs after a drag or track
/// press changes the handle so the host can update follow state.
pub fn vertical<T: ScrollTarget>(
    id: &'static str,
    target: &T,
    thumb_color: Rgba,
    active_color: Rgba,
    on_user_scroll: ScrollCallback,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<T> {
    // Persist across frames: `window.refresh()` during a drag re-runs render,
    // and allocating fresh state per frame would wipe `track` and `active`.
    let drag: Entity<Drag> = window.use_keyed_state(id, cx, |_, _| Drag::default());

    let prepaint_drag = drag.clone();
    let paint_drag = drag.clone();
    let paint_target = target.clone();

    let thumb = canvas(
        move |bounds, _window, cx| {
            prepaint_drag.update(cx, |state, _| {
                state.track = Some(bounds);
            });
        },
        move |bounds, (), window, cx| {
            let Some(rect) = thumb_bounds(bounds, paint_target.offset_y(), paint_target.max_offset_y())
            else {
                return;
            };
            let color = if paint_drag.read(cx).active {
                active_color
            } else {
                thumb_color
            };
            window.paint_quad(fill(rect, color).corner_radii(px(THUMB_WIDTH.as_f32() / 2.0)));
        },
    )
    .size_full();

    let down_drag = drag.clone();
    let down_target = target.clone();
    let down_notify = on_user_scroll.clone();
    let move_drag = drag.clone();
    let move_target = target.clone();
    let move_notify = on_user_scroll.clone();
    let up_drag = drag.clone();
    let up_notify = on_user_scroll.clone();
    let out_drag = drag.clone();
    let out_notify = on_user_scroll.clone();

    div()
        .id(id)
        .absolute()
        .top(TRACK_VERTICAL_INSET)
        .bottom(TRACK_VERTICAL_INSET)
        .right(TRACK_RIGHT_INSET)
        .w(TRACK_WIDTH)
        .on_mouse_down(MouseButton::Left, move |event, window, cx| {
            let state = *down_drag.read(cx);
            let Some(track) = state.track else {
                return;
            };
            let Some(thumb) =
                thumb_bounds(track, down_target.offset_y(), down_target.max_offset_y())
            else {
                return;
            };
            let y = event.position.y;
            let mut next = state;
            if y >= thumb.top() && y <= thumb.bottom() {
                next.grab = y.as_f32() - thumb.top().as_f32();
            } else {
                // Clicking the track jumps the thumb so it centres on the pointer.
                next.grab = thumb.size.height.as_f32() / 2.0;
                drag_to(&down_target, track, y, next.grab);
                down_notify(window, cx);
            }
            next.active = true;
            down_drag.update(cx, |state, _| *state = next);
            window.refresh();
            cx.stop_propagation();
        })
        .on_mouse_move(move |event, window, cx| {
            let state = *move_drag.read(cx);
            if !state.active {
                return;
            }
            if !event.dragging() {
                move_drag.update(cx, |state, _| state.active = false);
                window.refresh();
                return;
            }
            let Some(track) = state.track else {
                return;
            };
            drag_to(&move_target, track, event.position.y, state.grab);
            move_notify(window, cx);
            window.refresh();
        })
        .on_mouse_up(MouseButton::Left, move |_event, window, cx| {
            if up_drag.read(cx).active {
                up_drag.update(cx, |state, _| state.active = false);
                up_notify(window, cx);
                window.refresh();
            }
        })
        .on_mouse_up_out(MouseButton::Left, move |_event, window, cx| {
            if out_drag.read(cx).active {
                out_drag.update(cx, |state, _| state.active = false);
                out_notify(window, cx);
                window.refresh();
            }
        })
        .child(thumb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(50.0)), size(TRACK_WIDTH, px(200.0)))
    }

    #[test]
    fn fitting_content_paints_no_thumb() {
        assert!(thumb_bounds(track(), px(860.0), px(0.0)).is_none());
    }

    #[test]
    fn thumb_is_sized_by_content_ratio() {
        let thumb = thumb_bounds(track(), px(0.0), px(200.0)).expect("a thumb");
        assert_eq!(thumb.size.height, px(100.0));
        assert_eq!(thumb.top(), px(50.0));
        assert_eq!(thumb.right(), track().right() - THUMB_INSET);
    }

    #[test]
    fn thumb_travels_with_offset_and_clamps() {
        let top = thumb_bounds(track(), px(0.0), px(200.0)).expect("a thumb");
        assert_eq!(top.top(), px(50.0));
        let bottom = thumb_bounds(track(), px(-200.0), px(200.0)).expect("a thumb");
        assert!(
            (bottom.top().as_f32() - (50.0 + 200.0 - top.size.height.as_f32())).abs() < 0.1
        );
        let clamped = thumb_bounds(track(), px(-400.0), px(200.0)).expect("a thumb");
        assert_eq!(clamped.top(), bottom.top());
    }

    #[test]
    fn very_long_content_keeps_a_usable_thumb() {
        let tiny = Bounds::new(point(px(0.0), px(0.0)), size(TRACK_WIDTH, px(40.0)));
        let thumb = thumb_bounds(tiny, px(0.0), px(4000.0)).expect("a thumb");
        assert_eq!(thumb.size.height, MIN_THUMB);
    }

    #[test]
    fn drag_maps_top_and_bottom_to_scroll_range() {
        // Track 50..250, thumb 100 high, travel 100.
        let max = 200.0;
        assert!((offset_for_drag(200.0, 50.0, 50.0, 0.0, max) - 0.0).abs() < 0.01);
        assert!((offset_for_drag(200.0, 50.0, 150.0, 0.0, max) + 200.0).abs() < 0.01);
        assert!((offset_for_drag(200.0, 50.0, 100.0, 0.0, max) + 100.0).abs() < 0.01);
        // Overshooting past either end is clamped.
        assert!((offset_for_drag(200.0, 50.0, -500.0, 0.0, max) - 0.0).abs() < 0.01);
        assert!((offset_for_drag(200.0, 50.0, 900.0, 0.0, max) + 200.0).abs() < 0.01);
    }
}
