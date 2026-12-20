//! HTML to compact markdown: headings, paragraphs, lists, links, code, tables and quotes, with
//! scripts, navigation, footers and other page furniture left out.

use std::fmt::Write;

use super::address;
use super::html::{Token, decode, tokens};

/// Elements dropped with everything inside them.
const DROPPED: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "math", "nav", "footer", "aside", "form",
    "iframe", "object", "embed", "canvas", "button", "select", "dialog", "textarea",
];
const DROPPED_ROLES: &[&str] = &[
    "navigation",
    "banner",
    "contentinfo",
    "complementary",
    "search",
    "dialog",
    "menu",
    "menubar",
];
/// Class or id words that mark page furniture rather than content.
const DROPPED_CLASSES: &[&str] = &[
    "sidebar",
    "navbar",
    "nav",
    "menu",
    "breadcrumb",
    "breadcrumbs",
    "site-header",
    "site-footer",
    "footer",
    "cookie",
    "cookies",
    "cookie-banner",
    "advertisement",
    "ads",
    "share",
    "social",
    "mw-editsection",
];
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
/// A `main` or `article` shorter than this is not trusted to hold the page.
const MAIN_MINIMUM: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub title: String,
    pub markdown: String,
}

pub fn convert(html: &str, base: &str) -> Document {
    let mut renderer = Renderer {
        base: base.to_owned(),
        ..Renderer::default()
    };
    for token in tokens(html) {
        renderer.token(token);
    }
    renderer.finish()
}

#[derive(Default)]
struct Renderer {
    base: String,
    output: String,
    title: String,
    in_title: bool,
    skipping: Option<(String, usize)>,
    pending_space: bool,
    fresh_item: bool,
    lists: Vec<Option<usize>>,
    links: Vec<(usize, String)>,
    quotes: Vec<usize>,
    inline: Vec<(String, usize)>,
    pre: usize,
    fence: Option<usize>,
    table: Option<Table>,
    content_depth: usize,
    main: Option<(usize, Option<usize>)>,
    articles: Option<(usize, usize)>,
    article_start: Vec<usize>,
}

#[derive(Default)]
struct Table {
    depth: usize,
    rows: Vec<Vec<String>>,
    cell: Option<usize>,
}

impl Renderer {
    fn token(&mut self, token: Token<'_>) {
        if let Some((name, depth)) = &mut self.skipping {
            match &token {
                Token::Start { name: started, .. } if started == name => *depth += 1,
                Token::End { name: ended } if ended == name => *depth -= 1,
                _ => {}
            }
            if *depth == 0 {
                self.skipping = None;
            }
            return;
        }
        match token {
            Token::Text(text) => self.text(text),
            Token::Start { name, attributes } => self.start(&name, &attributes),
            Token::End { name } => self.end(&name),
        }
    }

    fn dropped(&self, name: &str, attributes: &[(String, String)]) -> bool {
        if DROPPED.contains(&name) || (name == "header" && self.content_depth == 0) {
            return true;
        }
        let attribute = |key: &str| Token::attribute(attributes, key);
        if attributes.iter().any(|(key, _)| key == "hidden")
            || attribute("aria-hidden") == "true"
            || DROPPED_ROLES.contains(&attribute("role"))
        {
            return true;
        }
        let structural = matches!(name, "html" | "body" | "main" | "article");
        !structural
            && [attribute("class"), attribute("id")].iter().any(|value| {
                value
                    .split_whitespace()
                    .any(|word| DROPPED_CLASSES.contains(&word.to_ascii_lowercase().as_str()))
            })
    }

    fn start(&mut self, name: &str, attributes: &[(String, String)]) {
        let formula = Token::attribute(attributes, "alttext");
        if name == "math" && !formula.is_empty() {
            self.space_before_inline();
            let _ = write!(self.output, "${}$", formula.trim());
        }
        if self.dropped(name, attributes) {
            if !VOID.contains(&name) {
                self.skipping = Some((name.to_owned(), 1));
            }
            return;
        }
        let attribute = |key: &str| Token::attribute(attributes, key).to_owned();
        match name {
            "title" => self.in_title = true,
            "base" => self.base = address::resolve(&self.base, &attribute("href")),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.block(2);
                let level = usize::from(name.as_bytes()[1] - b'0');
                self.output.push_str(&"#".repeat(level));
                self.output.push(' ');
            }
            "p" | "blockquote" | "figure" | "details" | "dl" => {
                self.block(2);
                if name == "blockquote" {
                    self.quotes.push(self.output.len());
                }
            }
            "div" | "section" | "summary" | "figcaption" | "dt" | "dd" | "address" | "center" => {
                self.block(1);
            }
            "main" | "article" => self.open_content(name),
            "ul" | "ol" | "menu" => self.open_list(name, &attribute("start")),
            "li" => self.open_item(),
            "br" => self.line_break(),
            "hr" => {
                self.block(2);
                self.output.push_str("---");
                self.block(2);
            }
            "pre" => self.open_pre(&attribute("class")),
            "code" if self.pre > 0 => self.code_language(&attribute("class")),
            "a" => self.open_link(&attribute("href")),
            "strong" | "b" => self.open_inline("**"),
            "em" | "i" => self.open_inline("_"),
            "code" | "kbd" | "samp" => self.open_inline("`"),
            "table" | "tr" | "td" | "th" => self.table_start(name),
            _ => {}
        }
    }

    fn end(&mut self, name: &str) {
        match name {
            "title" => self.in_title = false,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "figure" | "details" | "dl" => {
                self.block(2);
            }
            "blockquote" => self.close_quote(),
            "div" | "section" | "summary" | "figcaption" | "dt" | "dd" | "address" | "center"
            | "li" => self.block(1),
            "main" | "article" => self.close_content(name),
            "ul" | "ol" | "menu" => {
                self.lists.pop();
                self.block(if self.lists.is_empty() { 2 } else { 1 });
            }
            "pre" => self.close_pre(),
            "a" => self.close_link(),
            "strong" | "b" | "em" | "i" | "code" | "kbd" | "samp" if self.pre == 0 => {
                self.close_inline();
            }
            "table" | "tr" | "td" | "th" => self.table_end(name),
            _ => {}
        }
    }

    fn text(&mut self, raw: &str) {
        let text = decode(raw);
        if self.in_title {
            self.title.push_str(&text);
            return;
        }
        if self.pre > 0 {
            let text = if self.output.ends_with('\n') {
                text.strip_prefix('\n').unwrap_or(text.as_ref())
            } else {
                &text
            };
            self.output.push_str(text);
            return;
        }
        let mut words = text.split_whitespace().peekable();
        if words.peek().is_none() {
            self.pending_space |= !text.is_empty();
            return;
        }
        let mut space = self.pending_space || text.starts_with(char::is_whitespace);
        for word in words {
            if space && !self.output.is_empty() && !self.output.ends_with([' ', '\n', '[']) {
                self.output.push(' ');
            }
            self.output.push_str(word);
            space = true;
        }
        self.pending_space = text.ends_with(char::is_whitespace);
        self.fresh_item = false;
    }

    /// Ends the current line and leaves `newlines` line breaks, without a break at the start.
    fn block(&mut self, newlines: usize) {
        self.pending_space = false;
        if self.output.is_empty() || self.fresh_item || self.pre > 0 {
            return;
        }
        if let Some(table) = &self.table
            && table.cell.is_some()
        {
            self.output.push(' ');
            return;
        }
        let trimmed = self.output.trim_end_matches([' ', '\t']).len();
        self.output.truncate(trimmed);
        let present = self.output.len() - self.output.trim_end_matches('\n').len();
        for _ in present..newlines {
            self.output.push('\n');
        }
    }

    fn line_break(&mut self) {
        if self.pre > 0 {
            self.output.push('\n');
        } else {
            self.block(1);
        }
    }

    fn open_content(&mut self, name: &str) {
        self.block(2);
        self.content_depth += 1;
        if name == "main" {
            self.main.get_or_insert((self.output.len(), None));
        } else {
            self.article_start.push(self.output.len());
        }
    }

    fn close_content(&mut self, name: &str) {
        self.block(2);
        self.content_depth = self.content_depth.saturating_sub(1);
        let end = self.output.len();
        if name == "main" {
            if let Some((_, closed @ None)) = &mut self.main {
                *closed = Some(end);
            }
        } else if let Some(start) = self.article_start.pop() {
            let first = self.articles.map_or(start, |(first, _)| first.min(start));
            self.articles = Some((first, end));
        }
    }

    fn open_list(&mut self, name: &str, start: &str) {
        self.block(if self.lists.is_empty() { 2 } else { 1 });
        let first = start.parse().unwrap_or(1);
        self.lists.push((name == "ol").then_some(first));
    }

    fn open_item(&mut self) {
        self.fresh_item = false;
        self.block(1);
        let depth = self.lists.len().max(1) - 1;
        self.output.push_str(&"  ".repeat(depth));
        match self.lists.last_mut() {
            Some(Some(number)) => {
                let _ = write!(self.output, "{number}. ");
                *number += 1;
            }
            _ => self.output.push_str("- "),
        }
        self.fresh_item = true;
    }

    fn close_quote(&mut self) {
        self.block(2);
        let Some(start) = self.quotes.pop() else {
            return;
        };
        let mut quoted = String::new();
        for line in self.output[start..].trim_end().lines() {
            let _ = writeln!(quoted, "> {line}");
        }
        self.output.truncate(start);
        self.output.push_str(&quoted);
        self.block(2);
    }

    fn open_pre(&mut self, class: &str) {
        self.block(2);
        self.output.push_str("```");
        self.fence = Some(self.output.len());
        self.output.push_str(language(class));
        self.output.push('\n');
        self.pre += 1;
    }

    fn code_language(&mut self, class: &str) {
        let Some(fence) = self.fence else {
            return;
        };
        let name = language(class);
        if !name.is_empty() && self.output[fence..] == *"\n" {
            self.output.insert_str(fence, name);
        }
    }

    fn close_pre(&mut self) {
        if self.pre == 0 {
            return;
        }
        self.pre -= 1;
        self.fence = None;
        if !self.output.ends_with('\n') {
            self.output.push('\n');
        }
        self.output.push_str("```");
        self.block(2);
    }

    fn finish(mut self) -> Document {
        while !self.links.is_empty() {
            self.close_link();
        }
        let total = self.output.trim().len();
        let region = match self.main {
            Some((start, end)) => Some((start, end.unwrap_or(self.output.len()))),
            None => self.articles,
        };
        let chosen = region
            .filter(|(start, end)| {
                end > start && self.output[*start..*end].trim().len() >= MAIN_MINIMUM.min(total)
            })
            .map_or(self.output.as_str(), |(start, end)| {
                &self.output[start..end]
            });
        Document {
            title: self.title.split_whitespace().collect::<Vec<_>>().join(" "),
            markdown: tidy(chosen),
        }
    }
}

fn language(class: &str) -> &str {
    class
        .split_whitespace()
        .find_map(|word| {
            word.strip_prefix("language-")
                .or_else(|| word.strip_prefix("lang-"))
        })
        .unwrap_or("")
}

/// Trims every line and keeps at most one blank line in a row, outside code blocks too.
fn tidy(markdown: &str) -> String {
    let mut tidied = String::with_capacity(markdown.len());
    let mut blank = 0;
    for line in markdown.trim().lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        tidied.push_str(line);
        tidied.push('\n');
    }
    tidied.trim_end().to_owned()
}

mod inline;
mod table;

#[cfg(test)]
mod tests;
