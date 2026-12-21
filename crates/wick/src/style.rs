use std::io::IsTerminal;

mod theme;

pub use theme::{THEME_NAMES, Theme, resolve as resolve_theme};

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
    Ansi16,
    Palette256,
    TrueColor,
}

/// Colors from the wick palette, or plain text for pipes, `NO_COLOR` and dumb terminals.
#[derive(Debug, Clone, Copy)]
pub struct Painter {
    depth: Depth,
    theme: Theme,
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
            theme: Theme::Dark,
        }
    }

    #[cfg(test)]
    pub fn true_color() -> Self {
        Self {
            depth: Depth::TrueColor,
            theme: Theme::Dark,
        }
    }

    /// The same depth of color in another theme, for samples in `/theme`.
    pub fn with_theme(self, theme: Theme) -> Self {
        Self { theme, ..self }
    }

    /// The terminal's sixteen colors in the `ansi` theme, the detected depth otherwise.
    fn colors(self) -> Depth {
        if self.theme == Theme::Ansi && self.depth != Depth::Plain {
            Depth::Ansi16
        } else {
            self.depth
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
        Self {
            depth,
            theme: Theme::Dark,
        }
        .with_theme(theme::current())
    }

    pub fn paint(self, color: Color, text: &str) -> String {
        self.wrap(&self.foreground(color), text)
    }

    /// Foreground and background at once, for half-block pixel art.
    pub fn pair(self, foreground: Color, background: Color, text: &str) -> String {
        let code = match self.colors() {
            Depth::Plain => return text.to_owned(),
            Depth::TrueColor => {
                let (red, green, blue) = theme::rgb(self.theme, background);
                format!("{};48;2;{red};{green};{blue}", self.foreground(foreground))
            }
            Depth::Palette256 => format!(
                "{};48;5;{}",
                self.foreground(foreground),
                theme::palette_256(self.theme, background)
            ),
            Depth::Ansi16 => format!(
                "{};{}",
                self.foreground(foreground),
                theme::ansi(self.theme, background) + 10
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

    /// Italic in the terminal's own color, for emphasis and quotes.
    pub fn slanted(self, text: &str) -> String {
        self.wrap("3", text)
    }

    /// Bold and underlined in a color, for first-level headings.
    pub fn underlined(self, color: Color, text: &str) -> String {
        let code = format!("1;4;{}", self.foreground(color));
        self.wrap(&code, text)
    }

    /// Struck through in a color, for finished steps of the plan.
    pub fn struck(self, color: Color, text: &str) -> String {
        let code = format!("9;{}", self.foreground(color));
        self.wrap(&code, text)
    }

    pub fn on(self, color: Color, text: &str) -> String {
        let code = match self.colors() {
            Depth::Plain | Depth::Ansi16 => return text.to_owned(),
            Depth::TrueColor => {
                let (red, green, blue) = theme::background_rgb(self.theme, color);
                format!("48;2;{red};{green};{blue}")
            }
            Depth::Palette256 => format!("48;5;{}", theme::background_256(self.theme, color)),
        };
        self.wrap(&code, text)
    }

    /// Text over a diff line's background, in a color or the terminal's own; `strong` is the
    /// brighter background of the words that changed, bold where only sixteen colors exist.
    pub fn over(
        self,
        foreground: Option<Color>,
        background: Color,
        strong: bool,
        text: &str,
    ) -> String {
        let back = match self.colors() {
            Depth::Plain => return text.to_owned(),
            Depth::Ansi16 => String::from(if strong { "1" } else { "" }),
            Depth::TrueColor => {
                let (red, green, blue) = if strong {
                    theme::strong_background_rgb(self.theme, background)
                } else {
                    theme::background_rgb(self.theme, background)
                };
                format!("48;2;{red};{green};{blue}")
            }
            Depth::Palette256 if strong => {
                format!(
                    "48;5;{}",
                    theme::strong_background_256(self.theme, background)
                )
            }
            Depth::Palette256 => format!("48;5;{}", theme::background_256(self.theme, background)),
        };
        let front = self.foreground(foreground.unwrap_or(background));
        let code = [back, front]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(";");
        self.wrap(&code, text)
    }

    fn foreground(self, color: Color) -> String {
        match self.colors() {
            Depth::Plain => String::new(),
            Depth::TrueColor => {
                let (red, green, blue) = theme::rgb(self.theme, color);
                format!("38;2;{red};{green};{blue}")
            }
            Depth::Palette256 => format!("38;5;{}", theme::palette_256(self.theme, color)),
            Depth::Ansi16 => theme::ansi(self.theme, color).to_string(),
        }
    }

    fn wrap(self, code: &str, text: &str) -> String {
        if self.depth == Depth::Plain || code.is_empty() {
            return text.to_owned();
        }
        format!("\x1b[{code}m{text}\x1b[0m")
    }
}

/// The theme from `[interface] theme`, for every painter made after this.
pub fn use_theme(name: Option<&str>) -> Theme {
    let chosen = theme::resolve(name);
    theme::set(chosen);
    chosen
}
