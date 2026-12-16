//! Appearance. Follows the desktop's light/dark preference, dark by default when
//! the preference cannot be read.
//!
//! Reading is via `gsettings`, which is GNOME-shaped. On another desktop it fails
//! and the dark palette is used — a stale window colour is not worth a D-Bus
//! portal dependency here.

use gpui::Rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn detect() -> Self {
        let out = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "color-scheme"])
            .output();
        match out {
            Ok(o) if o.status.success() => {
                let s = String::from_utf8_lossy(&o.stdout);
                if s.contains("prefer-light") {
                    Mode::Light
                } else {
                    Mode::Dark
                }
            }
            _ => Mode::Dark,
        }
    }

    pub fn palette(self) -> Palette {
        match self {
            Mode::Dark => Palette {
                bg: rgb(0x11111b),
                surface: rgb(0x1e1e2e),
                border: rgb(0x313244),
                text: rgb(0xcdd6f4),
                muted: rgb(0x7f849c),
                ok: rgb(0xa6e3a1),
                bad: rgb(0xf38ba8),
                warn: rgb(0xf9e2af),
                accent: rgb(0x89b4fa),
                log_bg: rgb(0x181825),
            },
            Mode::Light => Palette {
                bg: rgb(0xeff1f5),
                surface: rgb(0xffffff),
                border: rgb(0xccd0da),
                text: rgb(0x4c4f69),
                muted: rgb(0x8c8fa1),
                ok: rgb(0x40a02b),
                bad: rgb(0xd20f39),
                warn: rgb(0xdf8e1d),
                accent: rgb(0x1e66f5),
                log_bg: rgb(0xe6e9ef),
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // `accent` styles focus rings once keyboard nav lands
pub struct Palette {
    pub bg: Rgba,
    pub surface: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub ok: Rgba,
    pub bad: Rgba,
    pub warn: Rgba,
    pub accent: Rgba,
    pub log_bg: Rgba,
}

fn rgb(hex: u32) -> Rgba {
    Rgba {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_converts_to_unit_range() {
        let p = Mode::Dark.palette();
        for c in [p.bg, p.text, p.accent] {
            assert!((0.0..=1.0).contains(&c.r));
            assert!((0.0..=1.0).contains(&c.g));
            assert!((0.0..=1.0).contains(&c.b));
        }
    }

    #[test]
    fn palettes_differ_between_modes() {
        assert_ne!(Mode::Dark.palette().bg, Mode::Light.palette().bg);
    }

    #[test]
    fn detect_never_panics_and_returns_a_mode() {
        let _ = Mode::detect();
    }
}
