use std::io::IsTerminal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Leaf,
    Moss,
    Stem,
    Dim,
    Amber,
    Flame,
    Rose,
    Added,
    Removed,
    Shade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Depth {
    Plain,
    Palette256,
    TrueColor,
}

/// Colors from the wick palette, or plain text for pipes, `NO_COLOR` and dumb terminals.
#[derive(Debug, Clone, Copy)]
pub struct Painter {
    depth: Depth,
}

impl Painter {
    pub fn for_stderr() -> Self {
        Self::detect(std::io::stderr().is_terminal())
    }

    pub fn for_stdout() -> Self {
        Self::detect(std::io::stdout().is_terminal())
    }

    #[cfg(test)]
    pub fn plain() -> Self {
        Self {
            depth: Depth::Plain,
        }
    }

    fn detect(is_terminal: bool) -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        let dumb = std::env::var("TERM").is_ok_and(|term| term == "dumb");
        let depth = if !is_terminal || no_color || dumb {
            Depth::Plain
        } else if std::env::var("COLORTERM")
            .is_ok_and(|value| value.contains("truecolor") || value.contains("24bit"))
        {
            Depth::TrueColor
        } else {
            Depth::Palette256
        };
        Self { depth }
    }

    pub fn paint(self, color: Color, text: &str) -> String {
        self.wrap(&self.foreground(color), text)
    }

    /// Foreground and background at once, for half-block pixel art.
    pub fn pair(self, foreground: Color, background: Color, text: &str) -> String {
        let code = match self.depth {
            Depth::Plain => return text.to_owned(),
            Depth::TrueColor => {
                let (red, green, blue) = rgb(background);
                format!("{};48;2;{red};{green};{blue}", self.foreground(foreground))
            }
            Depth::Palette256 => format!(
                "{};48;5;{}",
                self.foreground(foreground),
                palette_256(background)
            ),
        };
        self.wrap(&code, text)
    }

    /// Bold, in a color or in the terminal's own.
    pub fn bold(self, color: Option<Color>, text: &str) -> String {
        let code = match color {
            Some(color) => format!("1;{}", self.foreground(color)),
            None => "1".to_owned(),
        };
        self.wrap(&code, text)
    }

    /// Italic in a color, for the model's thinking.
    pub fn italic(self, color: Color, text: &str) -> String {
        let code = format!("3;{}", self.foreground(color));
        self.wrap(&code, text)
    }

    pub fn on(self, color: Color, text: &str) -> String {
        let code = match self.depth {
            Depth::Plain => return text.to_owned(),
            Depth::TrueColor => {
                let (red, green, blue) = background_rgb(color);
                format!("48;2;{red};{green};{blue}")
            }
            Depth::Palette256 => format!("48;5;{}", background_256(color)),
        };
        self.wrap(&code, text)
    }

    fn foreground(self, color: Color) -> String {
        match self.depth {
            Depth::Plain => String::new(),
            Depth::TrueColor => {
                let (red, green, blue) = rgb(color);
                format!("38;2;{red};{green};{blue}")
            }
            Depth::Palette256 => format!("38;5;{}", palette_256(color)),
        }
    }

    fn wrap(self, code: &str, text: &str) -> String {
        if self.depth == Depth::Plain || code.is_empty() {
            return text.to_owned();
        }
        format!("\x1b[{code}m{text}\x1b[0m")
    }
}

fn rgb(color: Color) -> (u8, u8, u8) {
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

fn palette_256(color: Color) -> u8 {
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

fn background_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Added => (0x16, 0x30, 0x2B),
        Color::Removed => (0x2E, 0x20, 0x23),
        Color::Shade => (0x26, 0x2B, 0x27),
        _ => (0x14, 0x18, 0x15),
    }
}

fn background_256(color: Color) -> u8 {
    match color {
        Color::Added => 23,
        Color::Removed => 52,
        Color::Shade => 236,
        _ => 234,
    }
}
