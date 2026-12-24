//! KiCad 10 Page Settings & Title Block editor (`.kicad_sch` and `.kicad_pcb`).
//!
//! Parses and losslessly patches top-level `(paper ...)` and `(title_block ...)` blocks
//! without disturbing any other bytes of the document, and renders a compact GPUI modal dialog.

use std::rc::Rc;

use gpui::{App, MouseButton, SharedString, Window, div, prelude::*, px};

use crate::editors::sexpr::{self, num, quote};
use crate::theme::Theme;
use crate::ui::{Icon, icon};

/// Standard KiCad paper size names in UI order.
pub const PAPER_SIZES: &[&str] = &[
    "A5", "A4", "A3", "A2", "A1", "A0", "USLetter", "USLegal", "USLedger", "A", "B", "C", "D", "E",
    "User",
];

/// Parsed KiCad `(paper ...)` and `(title_block ...)` metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct PageSettings {
    pub paper: String,
    pub portrait: bool,
    pub custom_width_mm: f64,
    pub custom_height_mm: f64,
    pub title: String,
    pub date: String,
    pub rev: String,
    pub company: String,
    pub comments: [String; 9],
}

impl Default for PageSettings {
    fn default() -> Self {
        Self {
            paper: "A4".to_string(),
            portrait: false,
            custom_width_mm: 297.0,
            custom_height_mm: 210.0,
            title: String::new(),
            date: String::new(),
            rev: String::new(),
            company: String::new(),
            comments: std::array::from_fn(|_| String::new()),
        }
    }
}

impl PageSettings {
    /// Landscape width × height in mm for standard KiCad sheet sizes, swapped when `portrait`.
    pub fn dimensions_mm(&self) -> (f64, f64) {
        if self.paper == "User" {
            return (
                self.custom_width_mm.max(10.0),
                self.custom_height_mm.max(10.0),
            );
        }
        let (w, h) = match self.paper.as_str() {
            "A5" => (210.0, 148.0),
            "A4" => (297.0, 210.0),
            "A3" => (420.0, 297.0),
            "A2" => (594.0, 420.0),
            "A1" => (841.0, 594.0),
            "A0" => (1189.0, 841.0),
            "A" => (279.4, 215.9),
            "B" => (431.8, 279.4),
            "C" => (558.8, 431.8),
            "D" => (863.6, 558.8),
            "E" => (1117.6, 863.6),
            "USLetter" => (279.4, 215.9),
            "USLegal" => (355.6, 215.9),
            "USLedger" => (431.8, 279.4),
            _ => (297.0, 210.0),
        };
        if self.portrait { (h, w) } else { (w, h) }
    }

    pub fn title_block_is_empty(&self) -> bool {
        self.title.is_empty()
            && self.date.is_empty()
            && self.rev.is_empty()
            && self.company.is_empty()
            && self.comments.iter().all(String::is_empty)
    }

    /// Format `(paper ...)` in KiCad 10 syntax (without leading indentation).
    pub fn format_paper(&self) -> String {
        let size = if self.paper.trim().is_empty() {
            "A4"
        } else {
            self.paper.trim()
        };
        if size == "User" {
            format!(
                "(paper \"User\" {} {})",
                num(self.custom_width_mm.max(10.0)).compact(),
                num(self.custom_height_mm.max(10.0)).compact()
            )
        } else if self.portrait {
            format!("(paper {} portrait)", quote(size).compact())
        } else {
            format!("(paper {})", quote(size).compact())
        }
    }

    /// Format `(title_block ...)` in KiCad 10 tab-indented syntax, or `None` when empty.
    pub fn format_title_block(&self) -> Option<String> {
        if self.title_block_is_empty() {
            return None;
        }
        let mut lines = vec!["(title_block".to_string()];
        if !self.title.is_empty() {
            lines.push(format!("\t\t(title {})", quote(&self.title).compact()));
        }
        if !self.date.is_empty() {
            lines.push(format!("\t\t(date {})", quote(&self.date).compact()));
        }
        if !self.rev.is_empty() {
            lines.push(format!("\t\t(rev {})", quote(&self.rev).compact()));
        }
        if !self.company.is_empty() {
            lines.push(format!("\t\t(company {})", quote(&self.company).compact()));
        }
        for (idx, comment) in self.comments.iter().enumerate() {
            if !comment.is_empty() {
                lines.push(format!(
                    "\t\t(comment {} {})",
                    idx + 1,
                    quote(comment).compact()
                ));
            }
        }
        lines.push("\t)".to_string());
        Some(lines.join("\n"))
    }
}

/// Top-level child list span `(start_byte, end_byte, keyword)` inside the root S-expression.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChildSpan {
    start: usize,
    end: usize,
    key: String,
}

fn scan_top_level_children(src: &str) -> Result<(usize, Vec<ChildSpan>), String> {
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    if b.get(i) != Some(&b'(') {
        return Err("Expected root S-expression '('".into());
    }
    i += 1;
    // Skip root keyword (e.g. `kicad_sch` or `kicad_pcb`).
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let root_kw_start = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'(' | b')' | b'"') {
        i += 1;
    }
    let root_kw = &src[root_kw_start..i];
    if !matches!(root_kw, "kicad_sch" | "kicad_pcb") {
        return Err(format!("Unsupported root document type: {root_kw}"));
    }

    let mut out = Vec::new();
    let mut depth = 1usize;
    let mut cur_start = None;
    let mut cur_key = String::new();
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if i < b.len() {
                    i += 1;
                }
            }
            b'(' => {
                if depth == 1 {
                    cur_start = Some(i);
                    let mut k = i + 1;
                    while k < b.len() && b[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    let ks = k;
                    while k < b.len()
                        && !b[k].is_ascii_whitespace()
                        && !matches!(b[k], b'(' | b')' | b'"')
                    {
                        k += 1;
                    }
                    cur_key = src[ks..k].to_string();
                }
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 1 {
                    if let Some(start) = cur_start.take() {
                        out.push(ChildSpan {
                            start,
                            end: i,
                            key: std::mem::take(&mut cur_key),
                        });
                    }
                } else if depth == 0 {
                    return Ok((i - 1, out));
                }
            }
            _ => i += 1,
        }
    }
    Err("Unterminated root S-expression".into())
}

/// Read just these two sections, even from a multi-megabyte board.
pub(crate) fn page_sections(
    src: &str,
) -> Result<(Option<sexpr::Sexpr>, Option<sexpr::Sexpr>), String> {
    let (_, spans) = scan_top_level_children(src)?;
    let read = |key: &str| {
        spans
            .iter()
            .find(|s| s.key == key)
            .map(|s| sexpr::parse(&src[s.start..s.end]).map_err(|e| e.to_string()))
            .transpose()
    };
    Ok((read("paper")?, read("title_block")?))
}

/// Read `(paper ...)` and `(title_block ...)` from `.kicad_sch` or `.kicad_pcb` source text.
pub fn parse_page_settings(src: &str) -> Result<PageSettings, String> {
    let (paper, title_block) = page_sections(src)?;
    let mut out = PageSettings::default();

    if let Some(node) = paper {
        let name = node.arg(0);
        if !name.is_empty() {
            out.paper = name;
        }
        if out.paper == "User" {
            if let Some(w) = node.num(1) {
                out.custom_width_mm = w;
            }
            if let Some(h) = node.num(2) {
                out.custom_height_mm = h;
            }
        }
        out.portrait = node.flag("portrait");
    }

    if let Some(node) = title_block {
        if let Some(n) = node.get("title") {
            out.title = n.arg(0);
        }
        if let Some(n) = node.get("date") {
            out.date = n.arg(0);
        }
        if let Some(n) = node.get("rev") {
            out.rev = n.arg(0);
        }
        if let Some(n) = node.get("company") {
            out.company = n.arg(0);
        }
        for c in node.all("comment") {
            if let Some(idx) = c.num(0).map(|n| n as usize)
                && (1..=9).contains(&idx)
            {
                out.comments[idx - 1] = c.arg(1);
            }
        }
    }

    Ok(out)
}

/// Losslessly patch `(paper ...)` and `(title_block ...)` in `.kicad_sch` or `.kicad_pcb` text.
/// Returns the original text untouched when `next` equals the currently stored settings.
pub fn apply_page_settings(src: &str, next: &PageSettings) -> Result<String, String> {
    let current = parse_page_settings(src)?;
    if current == *next {
        return Ok(src.to_string());
    }

    let (root_close, spans) = scan_top_level_children(src)?;
    let paper_span = spans.iter().find(|s| s.key == "paper").cloned();
    let tb_span = spans.iter().find(|s| s.key == "title_block").cloned();

    // Collect (start, end, replacement) edits and apply back-to-front so offsets stay valid.
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    let paper_text = next.format_paper();
    let tb_text = next.format_title_block();

    match (&paper_span, &tb_span) {
        (Some(p), Some(tb)) => {
            edits.push((p.start, p.end, paper_text));
            if let Some(formatted) = tb_text {
                edits.push((tb.start, tb.end, formatted));
            } else {
                // Remove whole line(s) occupied by `(title_block ...)`.
                let line_start = src[..tb.start]
                    .rfind('\n')
                    .map(|idx| idx + 1)
                    .unwrap_or(tb.start);
                let line_end = if src.as_bytes().get(tb.end) == Some(&b'\n') {
                    tb.end + 1
                } else {
                    tb.end
                };
                edits.push((line_start, line_end, String::new()));
            }
        }
        (Some(p), None) => {
            let replacement = match tb_text {
                Some(formatted) => format!("{paper_text}\n\t{formatted}"),
                None => paper_text,
            };
            edits.push((p.start, p.end, replacement));
        }
        (None, Some(tb)) => {
            let replacement = match tb_text {
                Some(formatted) => format!("{paper_text}\n\t{formatted}"),
                None => paper_text,
            };
            edits.push((tb.start, tb.end, replacement));
        }
        (None, None) => {
            // Insert right after header metadata (`uuid` / `general` / `generator_version` / `version`).
            let anchor = spans
                .iter()
                .rev()
                .find(|s| {
                    matches!(
                        s.key.as_str(),
                        "uuid" | "general" | "generator_version" | "generator" | "version"
                    )
                })
                .map(|s| s.end)
                .unwrap_or(root_close);
            let block = match tb_text {
                Some(formatted) => format!("\n\t{paper_text}\n\t{formatted}"),
                None => format!("\n\t{paper_text}"),
            };
            edits.push((anchor, anchor, block));
        }
    }

    edits.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out = src.to_string();
    for (start, end, rep) in edits {
        out.replace_range(start..end, &rep);
    }
    // Validate the patched text still parses cleanly.
    let _ = parse_page_settings(&out)?;
    Ok(out)
}

/// Which text field is actively focused for typing inside `PageSettingsDialogState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageSettingsField {
    Title,
    Date,
    Rev,
    Company,
    Comment(usize),
    CustomWidth,
    CustomHeight,
}

/// User actions emitted by the Page Settings modal dialog.
#[derive(Debug, Clone, PartialEq)]
pub enum PageSettingsAction {
    Close,
    Apply,
    SelectPaper(String),
    TogglePortrait,
    FocusField(PageSettingsField),
}

pub type PageSettingsCallback = Rc<dyn Fn(PageSettingsAction, &mut Window, &mut App)>;

/// Pure UI state for the Page Settings / Title Block modal dialog.
#[derive(Debug, Clone, Default)]
pub struct PageSettingsDialogState {
    pub is_open: bool,
    pub settings: PageSettings,
    pub focused: Option<PageSettingsField>,
    pub custom_w_text: String,
    pub custom_h_text: String,
    pub error: Option<String>,
}

impl PageSettingsDialogState {
    pub fn open(&mut self, settings: PageSettings) {
        self.custom_w_text = format!("{:.1}", settings.custom_width_mm);
        self.custom_h_text = format!("{:.1}", settings.custom_height_mm);
        self.settings = settings;
        self.focused = Some(PageSettingsField::Title);
        self.error = None;
        self.is_open = true;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.focused = None;
        self.error = None;
    }

    pub fn apply_action(&mut self, action: &PageSettingsAction) -> bool {
        match action {
            PageSettingsAction::Close => {
                self.close();
                true
            }
            PageSettingsAction::SelectPaper(name) => {
                self.settings.paper = name.clone();
                self.error = None;
                true
            }
            PageSettingsAction::TogglePortrait => {
                self.settings.portrait = !self.settings.portrait;
                true
            }
            PageSettingsAction::FocusField(field) => {
                self.focused = Some(*field);
                true
            }
            PageSettingsAction::Apply => {
                if self.settings.paper == "User" {
                    match (
                        self.custom_w_text.trim().parse::<f64>(),
                        self.custom_h_text.trim().parse::<f64>(),
                    ) {
                        (Ok(w), Ok(h))
                            if w.is_finite() && h.is_finite() && w >= 10.0 && h >= 10.0 =>
                        {
                            self.settings.custom_width_mm = w;
                            self.settings.custom_height_mm = h;
                            self.error = None;
                            true
                        }
                        _ => {
                            self.error = Some("Custom width and height must be >= 10 mm".into());
                            false
                        }
                    }
                } else {
                    self.error = None;
                    true
                }
            }
        }
    }

    /// Handle character input or backspace for the focused text field.
    pub fn push_char(&mut self, ch: &str) {
        if let Some(buf) = self.focused_buffer_mut() {
            buf.push_str(ch);
        }
    }

    pub fn pop_char(&mut self) {
        if let Some(buf) = self.focused_buffer_mut() {
            buf.pop();
        }
    }

    fn focused_buffer_mut(&mut self) -> Option<&mut String> {
        match self.focused? {
            PageSettingsField::Title => Some(&mut self.settings.title),
            PageSettingsField::Date => Some(&mut self.settings.date),
            PageSettingsField::Rev => Some(&mut self.settings.rev),
            PageSettingsField::Company => Some(&mut self.settings.company),
            PageSettingsField::Comment(i) => self.settings.comments.get_mut(i),
            PageSettingsField::CustomWidth => Some(&mut self.custom_w_text),
            PageSettingsField::CustomHeight => Some(&mut self.custom_h_text),
        }
    }
}

/// Render the Page Settings / Title Block modal overlay when open.
pub fn render_page_settings_dialog(
    state: &PageSettingsDialogState,
    theme: &Theme,
    on_action: &PageSettingsCallback,
) -> impl IntoElement {
    if !state.is_open {
        return div();
    }

    let (w_mm, h_mm) = state.settings.dimensions_mm();
    let cb_backdrop = on_action.clone();
    let cb_close = on_action.clone();
    let cb_cancel = on_action.clone();
    let cb_apply = on_action.clone();
    let cb_portrait = on_action.clone();

    let mut paper_row = div().flex().flex_row().flex_wrap().gap_1();
    for &size in PAPER_SIZES {
        let active = state.settings.paper == size;
        let cb = on_action.clone();
        let name = size.to_string();
        paper_row = paper_row.child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .cursor_pointer()
                .bg(if active { theme.active() } else { theme.bg() })
                .border_1()
                .border_color(if active { theme.accent() } else { theme.line() })
                .text_size(px(10.0))
                .text_color(if active { theme.text() } else { theme.dim() })
                .hover(|s| s.bg(theme.hover()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(PageSettingsAction::SelectPaper(name.clone()), window, cx);
                })
                .child(size),
        );
    }

    let field_row = |label: &'static str, value: &str, field: PageSettingsField| {
        let focused = state.focused == Some(field);
        let cb = on_action.clone();
        let shown = if focused {
            format!("{value}|")
        } else if value.is_empty() {
            "—".to_string()
        } else {
            value.to_string()
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                div()
                    .w(px(92.0))
                    .flex_shrink_0()
                    .text_size(px(11.0))
                    .text_color(theme.dim())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .py(px(3.0))
                    .cursor_pointer()
                    .bg(theme.bg())
                    .border_1()
                    .border_color(if focused {
                        theme.accent()
                    } else {
                        theme.line()
                    })
                    .text_size(px(11.0))
                    .text_color(if value.is_empty() && !focused {
                        theme.faint()
                    } else {
                        theme.text()
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(PageSettingsAction::FocusField(field), window, cx);
                    })
                    .child(SharedString::from(shown)),
            )
    };

    let mut form = div()
        .id("page-settings-scroll")
        .max_h(px(440.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(theme.faint())
                                .child("PAPER SIZE"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .child(div().text_size(px(10.0)).text_color(theme.dim()).child(
                                    SharedString::from(format!("{:.1} × {:.1} mm", w_mm, h_mm)),
                                ))
                                .when(state.settings.paper != "User", |el| {
                                    el.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .cursor_pointer()
                                            .bg(if state.settings.portrait {
                                                theme.active()
                                            } else {
                                                theme.raise()
                                            })
                                            .border_1()
                                            .border_color(if state.settings.portrait {
                                                theme.accent()
                                            } else {
                                                theme.line()
                                            })
                                            .text_size(px(10.0))
                                            .text_color(theme.text())
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                move |_, window, cx| {
                                                    cb_portrait(
                                                        PageSettingsAction::TogglePortrait,
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            )
                                            .child(if state.settings.portrait {
                                                "Portrait"
                                            } else {
                                                "Landscape"
                                            }),
                                    )
                                }),
                        ),
                )
                .child(paper_row),
        );

    if state.settings.paper == "User" {
        form = form
            .child(field_row(
                "Width (mm)",
                &state.custom_w_text,
                PageSettingsField::CustomWidth,
            ))
            .child(field_row(
                "Height (mm)",
                &state.custom_h_text,
                PageSettingsField::CustomHeight,
            ));
    }

    form = form
        .child(
            div()
                .pt_1()
                .text_size(px(10.0))
                .text_color(theme.faint())
                .child("TITLE BLOCK"),
        )
        .child(field_row(
            "Title",
            &state.settings.title,
            PageSettingsField::Title,
        ))
        .child(field_row(
            "Issue Date",
            &state.settings.date,
            PageSettingsField::Date,
        ))
        .child(field_row(
            "Revision",
            &state.settings.rev,
            PageSettingsField::Rev,
        ))
        .child(field_row(
            "Company",
            &state.settings.company,
            PageSettingsField::Company,
        ))
        .child(field_row(
            "Comment 1",
            &state.settings.comments[0],
            PageSettingsField::Comment(0),
        ))
        .child(field_row(
            "Comment 2",
            &state.settings.comments[1],
            PageSettingsField::Comment(1),
        ))
        .child(field_row(
            "Comment 3",
            &state.settings.comments[2],
            PageSettingsField::Comment(2),
        ))
        .child(field_row(
            "Comment 4",
            &state.settings.comments[3],
            PageSettingsField::Comment(3),
        ));

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.overlay_backdrop())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cb_backdrop(PageSettingsAction::Close, window, cx);
        })
        .child(
            div()
                .w(px(500.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .text_size(px(12.0))
                                .text_color(theme.text())
                                .child(icon(Icon::File).size(px(14.0)).text_color(theme.accent()))
                                .child("Page Settings & Title Block"),
                        )
                        .child(
                            div()
                                .p(px(3.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.hover()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(PageSettingsAction::Close, window, cx);
                                })
                                .child(icon(Icon::Close).size(px(12.0)).text_color(theme.dim())),
                        ),
                )
                .child(form)
                .when_some(state.error.clone(), |el, err| {
                    el.child(
                        div()
                            .px_3()
                            .py_1()
                            .bg(theme.bg())
                            .border_t_1()
                            .border_color(theme.line())
                            .text_size(px(11.0))
                            .text_color(theme.danger())
                            .child(SharedString::from(err)),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_t_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .cursor_pointer()
                                .bg(theme.panel())
                                .border_1()
                                .border_color(theme.line())
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_cancel(PageSettingsAction::Close, window, cx);
                                })
                                .child("Cancel"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .px_3()
                                .py_1()
                                .cursor_pointer()
                                .bg(theme.accent())
                                .border_1()
                                .border_color(theme.accent())
                                .text_size(px(11.0))
                                .text_color(theme.on_accent())
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_apply(PageSettingsAction::Apply, window, cx);
                                })
                                .child(
                                    icon(Icon::Check)
                                        .size(px(12.0))
                                        .text_color(theme.on_accent()),
                                )
                                .child("Apply"),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SCH: &str = "\
(kicad_sch
\t(version 20260306)
\t(generator \"eeschema\")
\t(uuid \"11111111-1111-4111-8111-111111111111\")
\t(paper \"A3\")
\t(title_block
\t\t(title \"Power Controller\")
\t\t(rev \"B\")
\t\t(company \"Example Corp\")
\t\t(comment 1 \"Rev B notes\")
\t)
\t(lib_symbols)
)
";

    const SAMPLE_PCB: &str = "\
(kicad_pcb
\t(version 20261031)
\t(general
\t\t(thickness 1.6)
\t)
\t(paper \"A4\")
\t(layers
\t\t(0 \"F.Cu\" signal)
\t)
)
";

    #[test]
    fn parses_and_leaves_unchanged_document_byte_identical() {
        let s = parse_page_settings(SAMPLE_SCH).unwrap();
        assert_eq!(s.paper, "A3");
        assert!(!s.portrait);
        assert_eq!(s.title, "Power Controller");
        assert_eq!(s.rev, "B");
        assert_eq!(s.company, "Example Corp");
        assert_eq!(s.comments[0], "Rev B notes");
        assert_eq!(apply_page_settings(SAMPLE_SCH, &s).unwrap(), SAMPLE_SCH);
    }

    #[test]
    fn inserts_title_block_on_pcb_and_preserves_layers_verbatim() {
        let mut s = parse_page_settings(SAMPLE_PCB).unwrap();
        assert_eq!(s.paper, "A4");
        assert!(s.title_block_is_empty());

        s.paper = "A3".into();
        s.portrait = true;
        s.title = "Main \"Rev 2\" Board".into();
        s.date = "2026-12-24".into();
        s.rev = "2.0".into();

        let patched = apply_page_settings(SAMPLE_PCB, &s).unwrap();
        assert!(patched.contains("\t(paper \"A3\" portrait)\n\t(title_block\n"));
        assert!(patched.contains("\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t)"));
        let reparsed = parse_page_settings(&patched).unwrap();
        assert_eq!(reparsed, s);
        assert_eq!(reparsed.dimensions_mm(), (297.0, 420.0));
    }

    #[test]
    fn removes_empty_title_block_and_supports_custom_user_paper() {
        let mut s = parse_page_settings(SAMPLE_SCH).unwrap();
        s.paper = "User".into();
        s.custom_width_mm = 250.0;
        s.custom_height_mm = 180.0;
        s.title.clear();
        s.rev.clear();
        s.company.clear();
        s.comments[0].clear();

        let patched = apply_page_settings(SAMPLE_SCH, &s).unwrap();
        assert!(patched.contains("\t(paper \"User\" 250 180)\n"));
        assert!(!patched.contains("(title_block"));
        assert!(patched.contains("\t(lib_symbols)"));
        let reparsed = parse_page_settings(&patched).unwrap();
        assert_eq!(reparsed, s);
        assert_eq!(reparsed.dimensions_mm(), (250.0, 180.0));
    }
}
