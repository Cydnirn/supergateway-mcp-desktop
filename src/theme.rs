//! Appearance. Follows the window's OS-reported light/dark appearance. The
//! palette is chosen from `WindowAppearance`, never by shelling out to
//! desktop-specific tools.

use gpui::{Rgba, WindowAppearance, rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dark,
    Light,
}

impl Mode {
    pub fn from_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_maps_to_mode() {
        assert_eq!(Mode::from_appearance(WindowAppearance::Dark), Mode::Dark);
        assert_eq!(
            Mode::from_appearance(WindowAppearance::VibrantDark),
            Mode::Dark
        );
        assert_eq!(Mode::from_appearance(WindowAppearance::Light), Mode::Light);
        assert_eq!(
            Mode::from_appearance(WindowAppearance::VibrantLight),
            Mode::Light
        );
    }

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
}
