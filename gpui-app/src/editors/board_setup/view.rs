//! How Board Setup looks.
use std::cell::Cell as Shared;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Font, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, ScrollStrategy, ShapedLine, SharedString,
    Stateful, TextRun, UniformListScrollHandle, Window, canvas, div, font, prelude::*, px, relative, uniform_list,
};

use super::{Action, BoardSetup, Cell, Choice, Kind, Tab, Table, TextBox, kind_of};
use crate::theme::Theme;
use crate::ui::{Icon, icon, tooltip};

pub type SetupCallback = Rc<dyn Fn(Action, &mut Window, &mut App)>;

const LINE: f32 = 18.;
const LETTER: f32 = 12.;

/// Where the rules are scrolled to, and where they were last drawn.
#[derive(Default)]
pub struct Sight {
    list: UniformListScrollHandle,
    /// The caret moved, so the text has to move under it.
    moved: Rc<Shared<bool>>,
    /// The left edge and the width of the text, in the window.
    frame: Rc<Shared<(f32, f32)>>,
    sideways: Rc<Shared<f32>>,
}
impl Sight {
    pub fn follow(&self, rules: &TextBox) {
        self.list.scroll_to_item(rules.line_of(rules.caret).0, ScrollStrategy::Center);
        self.moved.set(true);
    }
}

fn code_font() -> Font {
    font(if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "DejaVu Sans Mono"
    })
}
/// Tabs are drawn as four spaces.
fn seen(line: &str) -> String {
    line.replace('\t', "    ")
}
/// Byte `at` of the line, in what is drawn.
fn to_seen(line: &str, at: usize) -> usize {
    at + 3 * line[..at].matches('\t').count()
}
fn from_seen(line: &str, at: usize) -> usize {
    line.char_indices().map(|c| c.0).chain([line.len()]).min_by_key(|i| to_seen(line, *i).abs_diff(at)).unwrap_or(0)
}
fn shape(line: &str, theme: &Theme, window: &Window) -> ShapedLine {
    let text = seen(line);
    let color = if line.trim_start().starts_with('#') { theme.dim() } else { theme.text() };
    let run = TextRun { len: text.len(), font: code_font(), color: color.into(), background_color: None, underline: None, strikethrough: None };
    window.text_system().shape_line(text.into(), px(LETTER), &[run], None)
}

/// A drawing helper that knows the theme and whom to tell.
#[derive(Clone)]
struct Pen {
    t: Theme,
    on: SetupCallback,
}
impl Pen {
    fn press(&self, action: Action) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        let on = self.on.clone();
        move |_, window, cx| on(action.clone(), window, cx)
    }
    fn button(&self, id: &'static str, label: &'static str, image: Option<Icon>, action: Action) -> Stateful<Div> {
        let t = self.t;
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .py(px(3.))
            .flex_shrink_0()
            .whitespace_nowrap()
            .border_1()
            .cursor_pointer()
            .map(|d| match action {
                Action::Save => d.bg(t.accent()).border_color(t.accent()).text_color(t.on_accent()),
                _ => d.bg(t.raise()).border_color(t.line()).hover(move |s| s.bg(t.hover())),
            })
            .on_mouse_down(MouseButton::Left, self.press(action))
            .when_some(image, |d, i| d.child(icon(i).size(px(12.)).text_color(t.dim())))
            .child(label)
    }
    fn small(&self, id: (&'static str, usize), image: Icon, says: &'static str, action: Action) -> Stateful<Div> {
        let t = self.t;
        div()
            .id(id)
            .p(px(3.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover()))
            .tooltip(tooltip(says, None, t))
            .on_mouse_down(MouseButton::Left, self.press(action))
            .child(icon(image).size(px(12.)).text_color(t.dim()))
    }
    fn heading(&self, text: impl Into<SharedString>) -> Div {
        div().pt_2().pb_1().text_color(self.t.dim()).child(text.into())
    }
    fn hint(&self, text: impl Into<SharedString>) -> Div {
        div().py_1().text_size(px(11.)).text_color(self.t.dim()).child(text.into())
    }

    /// What is being typed, with its selection and its caret.
    fn typing(&self, field: &TextBox) -> Div {
        let (t, range) = (self.t, field.selected());
        let piece = |r: std::ops::Range<usize>| SharedString::from(field.text[r].to_owned());
        let caret = || div().w(px(1.)).h(px(13.)).flex_shrink_0().bg(t.accent());
        div()
            .flex()
            .items_center()
            .child(piece(0..range.start))
            .when(field.caret <= field.anchor, |d| d.child(caret()))
            .child(div().bg(t.accent()).text_color(t.on_accent()).child(piece(range.clone())))
            .when(field.caret > field.anchor, |d| d.child(caret()))
            .child(piece(range.end..field.text.len()))
    }

    fn cell(&self, s: &BoardSetup, at: Cell, width: Option<f32>) -> AnyElement {
        let t = self.t;
        let typing = s.field.as_ref().filter(|f| f.0 == at).map(|f| &f.1);
        let open = s.open_to(at);
        let kind = kind_of(at);
        let base = div()
            .id(SharedString::from(format!("cell-{:?}-{}-{}", at.0, at.1, at.2)))
            .h(px(22.))
            .px(px(6.))
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .map(|d| match width {
                Some(w) => d.w(px(w)).flex_shrink_0(),
                None => d.flex_1().min_w_0(),
            })
            .when(!matches!(kind, Kind::Text | Choice(_)), |d| d.justify_end());
        if let Some(field) = typing {
            return base.bg(t.bg()).border_1().border_color(t.accent()).cursor_text().child(self.typing(field)).into_any_element();
        }
        let text = s.text(at);
        let base = if open {
            let shown = if matches!(kind, Choice(_)) { t.panel() } else { t.bg() };
            base.bg(shown)
                .border_1()
                .border_color(t.line())
                .cursor_pointer()
                .hover(move |d| d.border_color(t.dim()))
                .on_mouse_down(MouseButton::Left, self.press(Action::Edit(at)))
        } else {
            base.text_color(t.dim())
        };
        match (text.is_empty(), kind) {
            // What applies here comes from the default class.
            (true, _) => base.text_color(t.faint()).child(SharedString::from(s.inherited(at).unwrap_or_default())),
            (_, Choice(_)) if matches!(at.0, Table::Drc | Table::Erc) => {
                let (image, color) = match text.as_str() {
                    "error" => (Icon::Error, t.danger()),
                    "warning" => (Icon::Warning, t.warn()),
                    _ => (Icon::EyeOff, t.faint()),
                };
                base.gap_1().child(icon(image).size(px(12.)).text_color(color)).child(SharedString::from(text))
            }
            (_, Choice(_)) if open => base.justify_between().child(SharedString::from(text)).child(icon(Icon::ChevronDown).size(px(10.)).text_color(t.dim())),
            _ => base.child(SharedString::from(text)),
        }
        .into_any_element()
    }

    /// Column heads over rows, with `tail` behind each row.
    fn grid(&self, s: &BoardSetup, table: Table, rows: &[usize], widths: &[Option<f32>], tail: impl Fn(usize) -> Vec<Stateful<Div>>) -> Div {
        let unit = if s.mils { "mil" } else { "mm" };
        let line = || div().flex().items_center().gap_1();
        let room = if table == Table::Class { 66. } else { 22. };
        let ends = |d: Div, tail: Vec<Stateful<Div>>| d.child(div().w(px(room)).flex_shrink_0().flex().justify_end().children(tail));
        let head = table.columns().iter().zip(widths).map(|(c, w)| {
            let label = if matches!(c.kind, Kind::Size | Kind::Length | Kind::Shift) { format!("{} {unit}", c.label) } else { c.label.to_owned() };
            div()
                .px(px(6.))
                .whitespace_nowrap()
                .overflow_hidden()
                .map(|d| match w {
                    Some(w) => d.w(px(*w)).flex_shrink_0(),
                    None => d.flex_1().min_w_0(),
                })
                .when(!matches!(c.kind, Kind::Text | Choice(_)), |d| d.flex().justify_end())
                .child(SharedString::from(label))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(ends(line().text_size(px(11.)).text_color(self.t.dim()).children(head), vec![]))
            .children(rows.iter().map(|&r| ends(line().children(widths.iter().enumerate().map(|(c, w)| self.cell(s, Cell(table, r, c), *w))), tail(r))))
    }
    fn gone(&self, table: Table, row: usize) -> Stateful<Div> {
        self.small((["layer", "board", "limit", "class", "pattern", "track", "via", "pair", "drc", "erc", "name"][table as usize], row), Icon::Delete, "Remove", Action::Remove(table, row))
    }
    /// Label and value, one below the other.
    fn list(&self, s: &BoardSetup, table: Table, wide: f32) -> Div {
        let unit = if s.mils { "mil" } else { "mm" };
        div().flex().flex_col().gap(px(2.)).children((0..s.rows(table)).map(|r| {
            let c = &table.columns()[r];
            let unit = if matches!(c.kind, Kind::Size | Kind::Length) { unit } else { "" };
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(wide)).flex_shrink_0().child(c.label))
                .child(self.cell(s, Cell(table, r, 0), if table == Table::Dimension { Some(252.) } else { Some(110.) }))
                .child(div().text_color(self.t.dim()).child(unit))
        }))
    }

    fn stackup(&self, s: &BoardSetup) -> Div {
        let copper = s.copper().len();
        let bar = div()
            .flex()
            .items_center()
            .gap_2()
            .child(SharedString::from(format!("{copper} copper layers")))
            .child(self.button("copper-more", "Add 2", Some(Icon::Plus), Action::Copper(true)))
            .when(copper > 2, |d| d.child(self.button("copper-less", "Remove 2", Some(Icon::Minus), Action::Copper(false))));
        if !s.has_stackup() {
            return div()
                .child(bar)
                .child(self.hint("This board has no stackup of its own yet, so KiCad assumes an even one."))
                .child(div().flex().child(self.button("make-stackup", "Set up the stackup", None, Action::MakeStackup)));
        }
        let rows: Vec<usize> = (0..s.rows(Table::Layer)).collect();
        let total = s.thickness();
        let total = if s.mils { format!("{:.2} mil", total / 0.0254) } else { format!("{total:.4} mm") };
        let widths = [Some(120.), Some(150.), None, Some(110.), Some(90.), Some(80.), Some(80.)];
        div()
            .child(bar.child(div().flex_1()).child(SharedString::from(format!("Board thickness {total}"))))
            .child(div().pt_2().child(self.grid(s, Table::Layer, &rows, &widths, |_| vec![])))
            .child(self.heading("Board finish"))
            .child(self.list(s, Table::Board, 260.))
    }
    fn classes(&self, s: &BoardSetup) -> Div {
        let rows = s.class_rows();
        let widths = [None, Some(84.), Some(74.), Some(80.), Some(80.), Some(86.), Some(88.), Some(90.), Some(80.)];
        let patterns: Vec<usize> = (0..s.rows(Table::Pattern)).collect();
        div()
            .child(self.hint("The first class wins where a net is in several. Grey figures come from the default class."))
            .child(self.grid(s, Table::Class, &rows, &widths, |r| {
                if s.is_default(r) {
                    return vec![];
                }
                vec![
                    self.small(("class-up", r), Icon::ChevronUp, "Goes before the one above", Action::Raise(r)),
                    self.small(("class-down", r), Icon::ChevronDown, "Goes after the one below", Action::Lower(r)),
                    self.gone(Table::Class, r),
                ]
            }))
            .child(div().pt_1().flex().child(self.button("add-class", "Add a class", Some(Icon::Plus), Action::Add(Table::Class))))
            .child(self.heading("Nets by name"))
            .child(self.hint("* stands for any letters, ? for one."))
            .child(self.grid(s, Table::Pattern, &patterns, &[None, Some(260.)], |r| vec![self.gone(Table::Pattern, r)]))
            .child(div().pt_1().flex().child(self.button("add-pattern", "Add a name", Some(Icon::Plus), Action::Add(Table::Pattern))))
    }
    fn sizes(&self, s: &BoardSetup) -> Div {
        let part = |table: Table, title: &'static str, id: &'static str, widths: &[Option<f32>]| {
            let rows: Vec<usize> = (0..s.rows(table)).collect();
            div()
                .flex_1()
                .min_w_0()
                .child(self.heading(title))
                .child(self.grid(s, table, &rows, widths, |r| vec![self.gone(table, r)]))
                .child(div().pt_1().flex().child(self.button(id, "Add", Some(Icon::Plus), Action::Add(table))))
        };
        div().child(self.hint("Sizes to choose from while routing, besides those of the net class.")).child(
            div()
                .flex()
                .gap_4()
                .child(part(Table::Track, "Tracks", "add-track", &[None]))
                .child(part(Table::Via, "Vias", "add-via", &[None, None]))
                .child(part(Table::Pair, "Differential pairs", "add-pair", &[None, None, None])),
        )
    }
    fn severity(&self, s: &BoardSetup) -> Div {
        let part = |table: Table, title: &'static str| {
            div().flex_1().min_w_0().child(self.heading(title)).children((0..s.rows(table)).map(|r| {
                let mut name = s.check_name(table, r).replace('_', " ");
                name[..1].make_ascii_uppercase();
                div()
                    .pb(px(2.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(SharedString::from(name)))
                    .child(self.cell(s, Cell(table, r, 0), Some(90.)))
            }))
        };
        div()
            .when(s.rows(Table::Drc) + s.rows(Table::Erc) == 0, |d| d.child(self.hint("This project lists no severities; KiCad's own apply.")))
            .child(div().flex().gap_4().child(part(Table::Drc, "Board (DRC)")).child(part(Table::Erc, "Schematic (ERC)")))
    }

    fn rules(&self, s: &BoardSetup, window: &mut Window) -> Div {
        let (t, sight, b) = (self.t, &s.sight, &s.rules);
        let text: Rc<str> = b.text.as_str().into();
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|m| m.0 + 1));
        let count = starts.len();
        let starts = Rc::new(starts);
        let line = {
            let (text, starts) = (text.clone(), starts.clone());
            move |n: usize| {
                let end = starts.get(n + 1).map_or(text.len(), |e| e - 1);
                (starts[n], text[starts[n]..end].to_owned())
            }
        };
        let (at, from, _) = b.line_of(b.caret);
        let caret_x = {
            let line = line(at).1;
            f32::from(shape(&line, &t, window).x_for_index(to_seen(&line, b.caret - from)))
        };
        let gutter = 16. + 7.5 * count.to_string().len() as f32;
        if sight.moved.take() {
            let room = (sight.frame.get().1 - gutter - 24.).max(80.);
            let least = (caret_x - room).max(0.);
            let now = sight.sideways.get();
            sight.sideways.set(if caret_x < now { (caret_x - 40.).max(0.) } else { now.max(least) });
        }
        let shift = sight.sideways.get();
        let (selected, caret) = (b.selected(), s.field.is_none().then_some((at, caret_x)));
        let spot = {
            let (line, frame) = (line.clone(), sight.frame.clone());
            move |n: usize, x: Pixels, window: &Window| {
                let (start, line) = line(n);
                let x = x - px(frame.get().0 + gutter - shift);
                start + from_seen(&line, shape(&line, &t, window).closest_index_for_x(x.max(px(0.))))
            }
        };
        let on = self.on.clone();
        let list = uniform_list("rules", count, move |range, window, _| {
            range
                .map(|n| {
                    let (start, own) = line(n);
                    let shaped = shape(&own, &t, window);
                    let x = |at: usize| f32::from(shaped.x_for_index(to_seen(&own, at)));
                    let end = start + own.len();
                    let marked = (selected.start <= end && selected.end > start && !selected.is_empty()).then(|| {
                        let from = x(selected.start.max(start) - start);
                        // A line break inside the selection shows as half a letter.
                        let to = if selected.end > end { f32::from(shaped.width) + 4. } else { x(selected.end - start) };
                        (from, to - from)
                    });
                    let (down, drag) = (spot.clone(), spot.clone());
                    let (on_down, on_drag) = (on.clone(), on.clone());
                    let color = if own.trim_start().starts_with('#') { t.dim() } else { t.text() };
                    div()
                        .id(n)
                        .w_full()
                        .h(px(LINE))
                        .relative()
                        .overflow_hidden()
                        .cursor_text()
                        .on_mouse_down(MouseButton::Left, move |e, window, cx| {
                            let at = down(n, e.position.x, window);
                            on_down(Action::Caret { at, keep: e.modifiers.shift, word: e.click_count == 2 }, window, cx)
                        })
                        .on_mouse_move(move |e: &MouseMoveEvent, window, cx| {
                            if e.pressed_button == Some(MouseButton::Left) {
                                on_drag(Action::Caret { at: drag(n, e.position.x, window), keep: true, word: false }, window, cx)
                            }
                        })
                        .when_some(marked, |d, (from, wide)| {
                            d.child(div().absolute().top_0().h_full().left(px(gutter + from - shift)).w(px(wide)).bg(t.active()))
                        })
                        .child(div().absolute().top_0().left(px(gutter - shift)).whitespace_nowrap().text_color(color).child(SharedString::from(seen(&own))))
                        .when_some(caret.filter(|c| c.0 == n), |d, (_, x)| {
                            d.child(div().absolute().top(px(2.)).h(px(LINE - 4.)).left(px(gutter + x - shift)).w(px(1.5)).bg(t.accent()))
                        })
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .h_full()
                                .w(px(gutter - 6.))
                                .pr_1()
                                .flex()
                                .justify_end()
                                .bg(t.panel())
                                .text_color(t.faint())
                                .child(SharedString::from((n + 1).to_string())),
                        )
                })
                .collect()
        })
        .track_scroll(sight.list.clone())
        .size_full();
        let frame = sight.frame.clone();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.hint("Checked by DRC on top of the constraints and net classes. The last rule that fits wins."))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .bg(t.bg())
                    .border_1()
                    .border_color(t.line())
                    .font(code_font())
                    .text_size(px(LETTER))
                    .line_height(px(LINE))
                    .child(canvas(move |b, _, _| frame.set((b.origin.x.into(), b.size.width.into())), |_, _, _, _| {}).absolute().size_full())
                    .child(list),
            )
    }
}

pub fn render(s: &BoardSetup, theme: &Theme, on: &SetupCallback, window: &mut Window) -> impl IntoElement + use<> {
    let t = *theme;
    let pen = Pen { t, on: on.clone() };
    let tabs = Tab::ALL.map(|tab| {
        let shown = s.tab == tab;
        div()
            .id(tab.label())
            .px_3()
            .py(px(6.))
            .cursor_pointer()
            .whitespace_nowrap()
            .border_b_2()
            .border_color(if shown { t.accent() } else { t.panel() })
            .text_color(if shown { t.text() } else { t.dim() })
            .hover(move |d| d.text_color(t.text()))
            .on_mouse_down(MouseButton::Left, pen.press(Action::Show(tab)))
            .child(tab.label())
    });
    let page = match s.tab {
        Tab::Rules => pen.rules(s, window),
        tab => {
            let inside = match tab {
                Tab::Stackup => pen.stackup(s),
                Tab::Layers => {
                    let rows: Vec<usize> = (0..s.rows(Table::Name)).collect();
                    div()
                        .child(pen.hint("The type tells an autorouter how a copper layer is used. A name of your own is shown in KiCad instead of the usual one."))
                        .child(pen.grid(s, Table::Name, &rows, &[Some(160.), Some(160.), Some(300.)], |_| vec![]))
                }
                Tab::Limits => div().child(pen.hint("The least this board allows, whatever the net classes say.")).child(pen.list(s, Table::Limit, 300.)),
                Tab::Classes => pen.classes(s),
                Tab::Sizes => pen.sizes(s),
                Tab::Stacks => {
                    let rows: Vec<usize> = (0..s.rows(Table::Stack)).collect();
                    let widths = [None, Some(86.), Some(86.), Some(82.), Some(84.), Some(86.), Some(80.), Some(80.), Some(64.), Some(68.)];
                    div()
                        .child(pen.hint("Place Microvia Stack and Ctrl+Shift+V while routing take one of these: a micro via for each step from layer to layer. Staggered, each lies its distance beside the last."))
                        .child(pen.grid(s, Table::Stack, &rows, &widths, |r| vec![pen.gone(Table::Stack, r)]))
                        .child(div().pt_1().flex().child(pen.button("add-stack", "Add a stack", Some(Icon::Plus), Action::Add(Table::Stack))))
                        .child(pen.hint("A size of 0 is that of the next via. The vias of a stack that is not staggered are always filled."))
                }
                Tab::Dimensions => div()
                    .child(pen.hint("Defaults for new dimensions. Use Edit Text & Graphics Properties to update existing dimensions."))
                    .child(pen.list(s, Table::Dimension, 210.))
                    .child(pen.hint("Existing dimensions keep their arrow lengths and extension offsets.")),
                Tab::Teardrops => {
                    let rows: Vec<usize> = (0..s.rows(Table::Drop)).collect();
                    let widths = [Some(150.), Some(92.), Some(92.), Some(92.), Some(92.), Some(92.), Some(84.), Some(90.), Some(70.)];
                    div()
                        .child(pen.hint("What new teardrops of pads and vias start with, in % of the pad's smaller side or the via. Edit Teardrops adds them, and existing ones keep what they have."))
                        .child(pen.grid(s, Table::Drop, &rows, &widths, |_| vec![]))
                        .child(pen.hint("Those of tracks always follow this page, in % of the wider track: they change with the next zone fill. Edit Teardrops switches them on."))
                }
                Tab::Zones => {
                    let rows: Vec<usize> = (0..s.rows(Table::Offset)).collect();
                    div()
                        .child(pen.hint("How far the pattern of hatched and thieving zones is moved on each layer, so that the holes of one layer need not lie over those of the next."))
                        .child(pen.grid(s, Table::Offset, &rows, &[Some(160.), Some(110.), Some(110.)], |_| vec![]))
                        .child(pen.hint("A zone with an offset of its own keeps that. Fill the zones again to see a change."))
                }
                _ => pen.severity(s),
            };
            div().flex_1().min_h_0().flex().flex_col().child(div().id(("setup-page", tab as usize)).flex_1().min_h_0().overflow_y_scroll().child(inside.pb_2()))
        }
    };
    let (says, color) = match (&s.error, s.leaving, s.changed()) {
        (Some(why), ..) => (why.as_str(), t.danger()),
        (_, true, _) => ("Nothing is saved yet. Press Esc or Cancel again to drop the changes.", t.warn()),
        (_, _, true) => ("Not saved yet", t.dim()),
        _ => ("", t.dim()),
    };
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .occlude()
        .bg(t.overlay_backdrop())
        .child(
            div()
                .w(px(980.))
                .max_w(relative(0.96))
                .h(px(640.))
                .max_h(relative(0.94))
                .flex()
                .flex_col()
                .bg(t.panel())
                .border_1()
                .border_color(t.rule())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .bg(t.raise())
                        .border_b_1()
                        .border_color(t.line())
                        .child(icon(Icon::Settings).size(px(15.)).text_color(t.accent()))
                        .child("Board Setup"),
                )
                .child(div().flex().flex_wrap().flex_shrink_0().px_1().border_b_1().border_color(t.line()).children(tabs))
                .child(page.px_3().pt_2())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .bg(t.raise())
                        .border_t_1()
                        .border_color(t.line())
                        .child(div().flex_1().min_w_0().text_size(px(11.)).text_color(color).child(SharedString::from(says.to_owned())))
                        .child(pen.button("setup-cancel", "Cancel", None, Action::Close))
                        .child(pen.button("setup-save", "Save", None, Action::Save)),
                ),
        )
}
