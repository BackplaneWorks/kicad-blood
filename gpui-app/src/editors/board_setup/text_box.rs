//! Text being typed: one line in a table, or a whole file.

use crate::theme::Theme;
use gpui::{App, Bounds, Pixels, Point, ShapedLine, TextRun, Window, fill, point, px, size};
use std::cell::RefCell;

#[derive(Debug, Clone, Default)]
pub struct TextBox {
    pub text: String,
    /// Byte offsets. What lies between them is selected.
    pub caret: usize,
    pub anchor: usize,
    lines: bool,
    past: Vec<(String, usize)>,
    future: Vec<(String, usize)>,
    /// The caret after the last typed letter, which the next one joins into one undo step.
    run: Option<usize>,
    /// Up and Down keep to this column across shorter lines.
    column: Option<usize>,
}

/// What a key asks of the clipboard.
#[derive(Debug, PartialEq)]
pub enum Clip {
    Copy(String),
    Paste,
}

impl TextBox {
    /// The text in a field with its caret and selection. A text wider than the field shows the part with the caret.
    pub(crate) fn draw_edit(&self, bounds: Bounds<Pixels>, t: &Theme, drawn: &RefCell<Option<(Point<Pixels>, ShapedLine)>>, window: &mut Window, cx: &mut App) {
        let (height, inset, font) = (px(14.), px(8.), window.text_style().font());
        let range = self.selected();
        let run = |len: usize, color: gpui::Rgba| TextRun { len, font: font.clone(), color: color.into(), background_color: None, underline: None, strikethrough: None };
        let runs: Vec<TextRun> = [run(range.start, t.text().into()), run(range.len(), t.on_accent().into()), run(self.text.len() - range.end, t.text().into())].into_iter().filter(|r| r.len > 0).collect();
        let line = window.text_system().shape_line(self.text.clone().into(), px(11.), &runs, None);
        let past = (line.x_for_index(self.caret) + inset * 2. - bounds.size.width).max(px(0.));
        let from = point(bounds.origin.x + inset - past, bounds.origin.y + (bounds.size.height - height) / 2.);
        let x = |at: usize| from.x + line.x_for_index(at);
        if !range.is_empty() {
            window.paint_quad(fill(Bounds::new(point(x(range.start), from.y), size(x(range.end) - x(range.start), height)), t.accent()));
        }
        _ = line.paint(from, height, window, cx);
        window.paint_quad(fill(Bounds::new(point(x(self.caret), from.y), size(px(1.), height)), t.accent()));
        *drawn.borrow_mut() = Some((from, line));
    }


    /// One line, all of it selected, so the first key replaces it.
    pub fn line(text: String) -> Self {
        Self { anchor: 0, caret: text.len(), text, ..Self::default() }
    }
    pub fn lines(text: String) -> Self {
        Self { text, lines: true, ..Self::default() }
    }
    pub fn selected(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    /// The line `at` is on, and its start and end.
    pub fn line_of(&self, at: usize) -> (usize, usize, usize) {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        (self.text[..at].matches('\n').count(), start, end)
    }
    pub fn go(&mut self, at: usize, keep: bool) {
        self.caret = at;
        if !keep {
            self.anchor = at;
        }
        (self.run, self.column) = (None, None);
    }
    pub fn select_word(&mut self, at: usize) {
        let part = |c: char| c.is_alphanumeric() || c == '_';
        let start = self.text[..at].char_indices().rev().take_while(|c| part(c.1)).last().map_or(at, |c| c.0);
        let end = at + self.text[at..].chars().take_while(|c| part(*c)).map(char::len_utf8).sum::<usize>();
        self.go(start, false);
        self.go(end, true);
    }
    pub fn insert(&mut self, new: &str) {
        let new = new.replace("\r\n", "\n");
        let new = if self.lines { new } else { new.replace('\n', " ").trim().to_owned() };
        self.put(&new, false);
    }
    /// Converts a UTF-8 byte index in `self.text` to a UTF-16 code-unit offset.
    pub fn byte_to_utf16(&self, byte_idx: usize) -> usize {
        let clamped = byte_idx.min(self.text.len());
        let mut utf16 = 0;
        for (i, ch) in self.text.char_indices() {
            if i >= clamped {
                break;
            }
            utf16 += ch.len_utf16();
        }
        utf16
    }
    /// Converts a UTF-16 code-unit offset to a valid UTF-8 char boundary in `self.text`.
    pub fn utf16_to_byte(&self, utf16_offset: usize) -> usize {
        let mut utf16 = 0;
        for (i, ch) in self.text.char_indices() {
            if utf16 >= utf16_offset {
                return i;
            }
            utf16 += ch.len_utf16();
        }
        self.text.len()
    }
    /// Current selection in UTF-16 code units, preserving reversed direction (`caret < anchor`).
    pub fn utf16_selection(&self) -> gpui::UTF16Selection {
        let a = self.byte_to_utf16(self.anchor);
        let c = self.byte_to_utf16(self.caret);
        gpui::UTF16Selection { range: a.min(c)..a.max(c), reversed: c < a }
    }
    /// Extracts the text for a UTF-16 range and returns the snapped UTF-16 range for IME reconversion.
    pub fn text_for_utf16_range(
        &self,
        range: std::ops::Range<usize>,
    ) -> (String, std::ops::Range<usize>) {
        let start_b = self.utf16_to_byte(range.start);
        let end_b = self.utf16_to_byte(range.end).max(start_b);
        let adj = self.byte_to_utf16(start_b)..self.byte_to_utf16(end_b);
        (self.text[start_b..end_b].to_owned(), adj)
    }
    /// Replaces either an explicit UTF-16 range or the current selection with `new`.
    pub fn replace_utf16_range(&mut self, range: Option<std::ops::Range<usize>>, new: &str) {
        if let Some(r) = range {
            let start_b = self.utf16_to_byte(r.start);
            let end_b = self.utf16_to_byte(r.end).max(start_b);
            self.go(start_b, false);
            self.go(end_b, true);
        }
        let new = new.replace("\r\n", "\n");
        let new = if self.lines { new } else { new.replace('\n', " ") };
        self.put(&new, true);
    }
    fn put(&mut self, new: &str, typed: bool) {
        let range = self.selected();
        if range.is_empty() && new.is_empty() {
            return;
        }
        if !(typed && range.is_empty() && self.run == Some(self.caret)) {
            self.past.push((self.text.clone(), self.caret));
        }
        self.future.clear();
        self.text.replace_range(range.clone(), new);
        self.go(range.start + new.len(), false);
        self.run = typed.then_some(self.caret);
    }
    fn turn(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.future, &mut self.past) } else { (&mut self.past, &mut self.future) };
        if let Some((text, caret)) = from.pop() {
            to.push((std::mem::replace(&mut self.text, text), self.caret));
            self.go(caret, false);
        }
    }
    fn before(&self, at: usize) -> usize {
        self.text[..at].chars().next_back().map_or(0, |c| at - c.len_utf8())
    }
    fn after(&self, at: usize) -> usize {
        self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }
    fn by_word(&self, at: usize, back: bool) -> usize {
        let part = |c: char| c.is_alphanumeric() || c == '_';
        let step = |at| if back { self.before(at) } else { self.after(at) };
        let next = |at: usize| if back { self.text[..at].chars().next_back() } else { self.text[at..].chars().next() };
        let mut at = at;
        while next(at).is_some_and(|c| !part(c)) {
            at = step(at);
        }
        while next(at).is_some_and(part) {
            at = step(at);
        }
        at
    }
    fn by_lines(&mut self, n: isize) -> usize {
        let (_, start, _) = self.line_of(self.caret);
        let column = self.column.unwrap_or_else(|| self.text[start..self.caret].chars().count());
        let mut at = self.caret;
        for _ in 0..n.unsigned_abs() {
            let (_, start, end) = self.line_of(at);
            at = match n < 0 {
                true if start == 0 => return 0,
                true => start - 1,
                false if end == self.text.len() => return end,
                false => end + 1,
            };
        }
        let (_, start, end) = self.line_of(at);
        self.column = Some(column);
        self.text[start..end].char_indices().nth(column).map_or(end, |c| start + c.0)
    }
    /// Every key of a text field that is not for the dialog around it.
    pub fn key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> Option<Clip> {
        let range = self.selected();
        let to = match (key, cmd) {
            ("left", false) if !range.is_empty() && !shift => range.start,
            ("right", false) if !range.is_empty() && !shift => range.end,
            ("left", false) => self.before(self.caret),
            ("right", false) => self.after(self.caret),
            ("left", true) => self.by_word(self.caret, true),
            ("right", true) => self.by_word(self.caret, false),
            ("home", true) => 0,
            ("end", true) => self.text.len(),
            ("home", false) => self.line_of(self.caret).1,
            ("end", false) => self.line_of(self.caret).2,
            ("up" | "down" | "pageup" | "pagedown", _) if self.lines => {
                let n = if key.starts_with("page") { 20 } else { 1 };
                let at = self.by_lines(if key.ends_with("up") { -n } else { n });
                let column = self.column;
                self.go(at, shift);
                self.column = column;
                return None;
            }
            ("a", true) => {
                self.go(0, false);
                self.go(self.text.len(), true);
                return None;
            }
            ("c" | "x", true) => {
                if range.is_empty() {
                    return None;
                }
                let text = self.text[range].to_owned();
                if key == "x" {
                    self.put("", false);
                }
                return Some(Clip::Copy(text));
            }
            ("v", true) => return Some(Clip::Paste),
            ("z", true) => return { self.turn(shift); None },
            ("y", true) => return { self.turn(true); None },
            ("backspace" | "delete", _) => {
                if range.is_empty() {
                    self.anchor = match (key == "backspace", cmd) {
                        (true, true) => self.by_word(self.caret, true),
                        (true, false) => self.before(self.caret),
                        (false, true) => self.by_word(self.caret, false),
                        (false, false) => self.after(self.caret),
                    };
                }
                return { self.put("", false); None };
            }
            ("enter", _) if self.lines => {
                let (_, start, _) = self.line_of(range.start);
                let indent: String = self.text[start..range.start].chars().take_while(|c| matches!(c, ' ' | '\t')).collect();
                return { self.put(&format!("\n{indent}"), false); None };
            }
            ("tab", false) if self.lines => return { self.put("\t", false); None },
            _ => {
                if let Some(typed) = typed {
                    self.put(typed, true);
                }
                return None;
            }
        };
        self.go(to, shift);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(b: &mut TextBox, keys: &[&str]) {
        for k in keys {
            let (cmd, rest) = k.strip_prefix('^').map_or((false, *k), |r| (true, r));
            let (shift, rest) = rest.strip_prefix('+').map_or((false, rest), |r| (true, r));
            b.key(rest, cmd, shift, (!cmd && rest.chars().count() == 1).then_some(rest));
        }
    }

    #[test]
    fn typing_replaces_the_selection_and_undoes_as_one() {
        let mut b = TextBox::line("0.2".into());
        keys(&mut b, &["0", ".", "3"]);
        assert_eq!(b.text, "0.3");
        keys(&mut b, &["^z"]);
        // The first letter replaced a selection; the rest joined it.
        assert_eq!(b.text, "0.2");
        keys(&mut b, &["^+z"]);
        assert_eq!(b.text, "0.3");
    }

    #[test]
    fn lines_words_and_letters_wider_than_a_byte() {
        let mut b = TextBox::lines("(rule µm\n\t(x)\n)".into());
        keys(&mut b, &["end", "backspace", "backspace"]);
        assert_eq!(b.text, "(rule \n\t(x)\n)");
        keys(&mut b, &["down", "end", "enter", "y"]);
        assert_eq!(b.text, "(rule \n\t(x)\n\ty\n)");
        keys(&mut b, &["^home", "right", "^+right"]);
        assert_eq!(&b.text[b.selected()], "rule");
        assert_eq!(b.key("c", true, false, None), Some(Clip::Copy("rule".into())));
        keys(&mut b, &["pagedown"]);
        assert_eq!(b.caret, b.text.len());
        // Up and down come back to the column they left.
        let mut b = TextBox::lines("abcdef\nx\nabcdef".into());
        b.go(4, false);
        keys(&mut b, &["down", "down"]);
        assert_eq!(b.caret, 13);
        b.insert("1\r\n2");
        assert!(b.text.ends_with("abcd1\n2ef"));
    }

    #[test]
    fn utf16_selection_reconversion_and_replace_handle_surrogate_pairs_and_reversed_selection() {
        let mut b = TextBox::line("A😀B".into());
        // Select '😀' backwards (byte 5 -> byte 1): UTF-16 range is 1..3, reversed = true.
        b.go(5, false);
        b.go(1, true);
        let sel = b.utf16_selection();
        assert_eq!(sel.range, 1..3);
        assert!(sel.reversed);

        // IME reconversion text_for_utf16_range returns the exact emoji and adjusted UTF-16 range.
        let (sub, adj) = b.text_for_utf16_range(1..3);
        assert_eq!(sub, "😀");
        assert_eq!(adj, 1..3);

        // Mid-surrogate UTF-16 index (2) snaps safely to a UTF-8 char boundary without panicking.
        let (_, snapped) = b.text_for_utf16_range(2..4);
        assert_eq!(snapped, 3..4);

        // Committing "C" replaces the backwards selection and yields "ACB" with caret at UTF-16 2.
        b.replace_utf16_range(None, "C");
        assert_eq!(b.text, "ACB");
        assert_eq!(b.utf16_selection().range, 2..2);
        assert!(!b.utf16_selection().reversed);

        // Explicit UTF-16 range replacement works for IME reconversion commits.
        b.replace_utf16_range(Some(1..2), "XY");
        assert_eq!(b.text, "AXYB");
        assert_eq!(b.utf16_selection().range, 3..3);
    }
}
