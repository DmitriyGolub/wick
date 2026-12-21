//! The palettes: dark and light backgrounds, the terminal's own sixteen colors, and variants
//! that show diffs in blue and orange for people who tell red from green poorly.

use std::sync::atomic::{AtomicU8, Ordering};

use super::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
    Ansi,
    DarkColorBlind,
    LightColorBlind,
}

/// What `[interface] theme` and `/theme` take; `auto` picks dark or light.
pub const THEME_NAMES: [&str; 6] = [
    "auto",
    "dark",
    "light",
    "ansi",
    "dark-colorblind",
    "light-colorblind",
];

const UNSET: u8 = u8::MAX;
static CURRENT: AtomicU8 = AtomicU8::new(UNSET);

impl Theme {
    const ALL: [Self; 5] = [
        Self::Dark,
        Self::Light,
        Self::Ansi,
        Self::DarkColorBlind,
        Self::LightColorBlind,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::Ansi => "ansi",
            Self::DarkColorBlind => "dark-colorblind",
            Self::LightColorBlind => "light-colorblind",
        }
    }

    /// A theme by name; `auto` and unknown words are `None`.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|theme| theme.name() == name)
    }

    fn is_light(self) -> bool {
        matches!(self, Self::Light | Self::LightColorBlind)
    }

    fn is_color_blind(self) -> bool {
        matches!(self, Self::DarkColorBlind | Self::LightColorBlind)
    }
}

/// The theme `name` stands for; `auto`, unset or unknown follow the terminal's background.
pub fn resolve(name: Option<&str>) -> Theme {
    name.and_then(Theme::parse).unwrap_or_else(|| {
        let light = std::env::var("COLORFGBG")
            .ok()
            .and_then(|value| background_is_light(&value));
        if light == Some(true) {
            Theme::Light
        } else {
            Theme::Dark
        }
    })
}

/// `COLORFGBG` as rxvt, Konsole and iTerm2 set it, `foreground;background`: the background is
/// light when it is white or one of the bright colors.
fn background_is_light(value: &str) -> Option<bool> {
    let background: u8 = value.rsplit(';').next()?.trim().parse().ok()?;
    Some(background == 7 || (9..=15).contains(&background))
}

/// The theme painters made from now on use.
pub fn current() -> Theme {
    let stored = CURRENT.load(Ordering::Relaxed);
    Theme::ALL
        .get(usize::from(stored))
        .copied()
        .unwrap_or_else(|| {
            let theme = resolve(None);
            set(theme);
            theme
        })
}

pub fn set(theme: Theme) {
    let index = Theme::ALL
        .iter()
        .position(|candidate| *candidate == theme)
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(UNSET);
    CURRENT.store(index, Ordering::Relaxed);
}

pub fn rgb(theme: Theme, color: Color) -> (u8, u8, u8) {
    match (theme.is_color_blind(), theme.is_light(), color) {
        (true, false, Color::Added) => (0x7C, 0xB8, 0xF0),
        (true, false, Color::Removed) => (0xF0, 0xA8, 0x5C),
        (true, true, Color::Added) => (0x1F, 0x5F, 0xB0),
        (true, true, Color::Removed) => (0xA8, 0x55, 0x00),
        (_, false, _) => dark_rgb(color),
        (_, true, _) => light_rgb(color),
    }
}

fn dark_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Leaf => (0xA8, 0xC9, 0x8F),
        Color::Moss => (0x8F, 0xB0, 0x8A),
        Color::Stem => (0x4A, 0x5E, 0x4B),
        Color::Dim => (0x8A, 0x87, 0x7E),
        Color::Amber => (0xF2, 0xCF, 0x7A),
        Color::Flame => (0xD9, 0x82, 0x3B),
        Color::Rose | Color::Removed => (0xE8, 0x94, 0x9B),
        Color::Added => (0x7F, 0xD0, 0xC4),
        Color::Shade => (0x2A, 0x30, 0x2B),
    }
}

fn light_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Leaf => (0x3D, 0x7A, 0x2C),
        Color::Moss => (0x4A, 0x75, 0x45),
        Color::Stem => (0xA9, 0xB8, 0xA9),
        Color::Dim => (0x6E, 0x6A, 0x60),
        Color::Amber => (0x96, 0x68, 0x00),
        Color::Flame => (0xB0, 0x55, 0x10),
        Color::Rose | Color::Removed => (0xB0, 0x38, 0x48),
        Color::Added => (0x1E, 0x7A, 0x6C),
        Color::Shade => (0xE6, 0xEA, 0xE6),
    }
}

pub fn palette_256(theme: Theme, color: Color) -> u8 {
    match (theme.is_color_blind(), theme.is_light(), color) {
        (true, false, Color::Added) => 75,
        (true, false, Color::Removed) => 215,
        (true, true, Color::Added) => 25,
        (true, true, Color::Removed) => 130,
        (_, false, _) => dark_256(color),
        (_, true, _) => light_256(color),
    }
}

fn dark_256(color: Color) -> u8 {
    match color {
        Color::Leaf => 150,
        Color::Moss => 108,
        Color::Stem => 59,
        Color::Dim => 245,
        Color::Amber => 222,
        Color::Flame => 172,
        Color::Rose | Color::Removed => 210,
        Color::Added => 116,
        Color::Shade => 236,
    }
}

fn light_256(color: Color) -> u8 {
    match color {
        Color::Leaf => 64,
        Color::Moss => 65,
        Color::Stem => 250,
        Color::Dim => 242,
        Color::Amber => 136,
        Color::Flame => 130,
        Color::Rose | Color::Removed => 131,
        Color::Added => 30,
        Color::Shade => 254,
    }
}

/// The terminal's own color for `color`, as an SGR foreground code.
pub fn ansi(theme: Theme, color: Color) -> u8 {
    match (theme.is_color_blind(), color) {
        (true, Color::Added) => 34,
        (_, Color::Leaf) => 92,
        (_, Color::Moss | Color::Added) => 32,
        (_, Color::Stem | Color::Dim | Color::Shade) => 90,
        (true, Color::Removed) | (_, Color::Amber | Color::Flame) => 33,
        (_, Color::Rose | Color::Removed) => 31,
    }
}

pub fn background_rgb(theme: Theme, color: Color) -> (u8, u8, u8) {
    match (theme.is_color_blind(), theme.is_light(), color) {
        (true, false, Color::Added) => (0x14, 0x24, 0x38),
        (true, false, Color::Removed) => (0x36, 0x26, 0x12),
        (true, true, Color::Added) => (0xDD, 0xEA, 0xFA),
        (true, true, Color::Removed) => (0xFB, 0xE8, 0xD2),
        (_, false, Color::Added) => (0x16, 0x30, 0x2B),
        (_, false, Color::Removed) => (0x2E, 0x20, 0x23),
        (_, false, Color::Shade) => (0x26, 0x2B, 0x27),
        (_, false, _) => (0x14, 0x18, 0x15),
        (_, true, Color::Added) => (0xDC, 0xF2, 0xE6),
        (_, true, Color::Removed) => (0xFA, 0xE2, 0xE4),
        (_, true, Color::Shade) => (0xEE, 0xF1, 0xEE),
        (_, true, _) => (0xF5, 0xF7, 0xF5),
    }
}

/// The background of the changed words in a diff line: the line's background a third of the
/// way toward the text color.
pub fn strong_background_rgb(theme: Theme, color: Color) -> (u8, u8, u8) {
    let (red, green, blue) = background_rgb(theme, color);
    let (text_red, text_green, text_blue) = rgb(theme, color);
    let blend = |from: u8, to: u8| {
        let from = i32::from(from);
        let mixed = from + (i32::from(to) - from) / 3;
        u8::try_from(mixed).unwrap_or(u8::MAX)
    };
    (
        blend(red, text_red),
        blend(green, text_green),
        blend(blue, text_blue),
    )
}

pub fn strong_background_256(theme: Theme, color: Color) -> u8 {
    match (theme.is_color_blind(), theme.is_light(), color) {
        (true, false, Color::Added) => 18,
        (true, false, Color::Removed) => 94,
        (true, true, Color::Added) => 153,
        (true, true, Color::Removed) => 222,
        (_, false, Color::Added) => 29,
        (_, false, Color::Removed) => 88,
        (_, true, Color::Added) => 157,
        (_, true, Color::Removed) => 217,
        _ => background_256(theme, color),
    }
}

pub fn background_256(theme: Theme, color: Color) -> u8 {
    match (theme.is_color_blind(), theme.is_light(), color) {
        (true, false, Color::Added) => 17,
        (true, false, Color::Removed) => 58,
        (true, true, Color::Added) => 189,
        (true, true, Color::Removed) => 223,
        (_, false, Color::Added) => 23,
        (_, false, Color::Removed) => 52,
        (_, false, Color::Shade) => 236,
        (_, false, _) => 234,
        (_, true, Color::Added) => 194,
        (_, true, Color::Removed) => 224,
        (_, true, _) => 255,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_but_auto_is_a_theme() {
        for name in THEME_NAMES {
            assert_eq!(
                Theme::parse(name).map(Theme::name),
                (name != "auto").then_some(name)
            );
        }
        assert_eq!(resolve(Some("light")), Theme::Light);
    }

    #[test]
    fn a_white_or_bright_background_is_light() {
        assert_eq!(background_is_light("0;15"), Some(true));
        assert_eq!(background_is_light("12;7"), Some(true));
        assert_eq!(background_is_light("15;0"), Some(false));
        assert_eq!(background_is_light("15;default;0"), Some(false));
        assert_eq!(background_is_light("nonsense"), None);
    }

    #[test]
    fn color_blind_diffs_are_blue_and_orange() {
        assert_eq!(ansi(Theme::DarkColorBlind, Color::Added), 34);
        assert_eq!(ansi(Theme::Dark, Color::Added), 32);
        let (red, _, blue) = rgb(Theme::LightColorBlind, Color::Added);
        assert!(blue > red);
        assert_ne!(
            rgb(Theme::Light, Color::Dim),
            rgb(Theme::Dark, Color::Dim),
            "gray text is darker on a light background"
        );
    }
}
