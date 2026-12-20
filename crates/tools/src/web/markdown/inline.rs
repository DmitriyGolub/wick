//! Links and inline marks: bold, emphasis and code.

use std::fmt::Write;

use super::Renderer;
use crate::web::address;

impl Renderer {
    pub(super) fn open_link(&mut self, href: &str) {
        let href = href.trim();
        let target = if href.is_empty()
            || href.starts_with('#')
            || href.to_ascii_lowercase().starts_with("javascript:")
        {
            String::new()
        } else {
            address::resolve(&self.base, href)
        };
        self.space_before_inline();
        self.output.push('[');
        self.links.push((self.output.len(), target));
    }

    pub(super) fn close_link(&mut self) {
        let Some((start, target)) = self.links.pop() else {
            return;
        };
        let label = self.output.split_off(start);
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        self.output.pop();
        if label.is_empty() {
            return;
        }
        if target.is_empty() || target == label {
            self.output.push_str(&label);
        } else {
            let _ = write!(self.output, "[{label}]({target})");
        }
    }

    pub(super) fn space_before_inline(&mut self) {
        if self.pending_space && !self.output.ends_with([' ', '\n', '[']) && !self.output.is_empty()
        {
            self.output.push(' ');
        }
        self.pending_space = false;
    }

    pub(super) fn open_inline(&mut self, marker: &str) {
        if self.pre > 0 {
            return;
        }
        self.space_before_inline();
        self.output.push_str(marker);
        self.inline.push((marker.to_owned(), self.output.len()));
    }

    pub(super) fn close_inline(&mut self) {
        let Some((marker, start)) = self.inline.pop() else {
            return;
        };
        if start > self.output.len() {
            return;
        }
        let trimmed = self.output.trim_end().len().max(start);
        let had_space = trimmed < self.output.len();
        self.output.truncate(trimmed);
        if self.output.len() == start {
            self.output.truncate(start - marker.len());
        } else {
            self.output.push_str(&marker);
        }
        self.pending_space |= had_space;
    }
}
