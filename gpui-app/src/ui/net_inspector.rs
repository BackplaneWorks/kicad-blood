//! The net inspector: every net of the board with its class, its parts and its length.
use std::rc::Rc;

use gpui::{MouseButton, SharedString, div, prelude::*, px, uniform_list};

use crate::engine::{NetRow, net_shown};
use crate::theme::Theme;
use crate::ui::{Icon, PanelId, UiAction, UiCallback, format_coord, icon, tooltip};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetColumn {
    #[default]
    Name,
    Class,
    Pads,
    Vias,
    Tracks,
    Down,
    Length,
    Open,
}
use NetColumn::*;

impl NetColumn {
    const ALL: [Self; 8] = [Name, Class, Pads, Vias, Tracks, Down, Length, Open];
    fn label(self) -> &'static str {
        match self {
            Name => "Net",
            Class => "Net class",
            Pads => "Pads",
            Vias => "Vias",
            Tracks => "Tracks",
            Down => "Through vias",
            Length => "Length",
            Open => "Unrouted",
        }
    }
    /// `None` takes what the others leave.
    fn width(self) -> Option<f32> {
        match self {
            Name => None,
            Class => Some(170.),
            Pads | Vias => Some(54.),
            Open => Some(72.),
            _ => Some(104.),
        }
    }
    fn is_text(self) -> bool {
        matches!(self, Name | Class)
    }
}

#[derive(Debug, Clone, Default)]
pub struct NetInspectorState {
    pub is_open: bool,
    pub rows: Rc<Vec<NetRow>>,
    /// Which rows are on show, in order.
    shown: Rc<Vec<usize>>,
    pub sort: NetColumn,
    pub down: bool,
    pub filter: String,
    /// The filter is being typed.
    pub typing: bool,
}

impl NetInspectorState {
    pub fn set_rows(&mut self, rows: Vec<NetRow>) {
        self.rows = Rc::new(rows);
        self.arrange();
    }
    /// The same column again turns the order round. Numbers begin with the largest.
    pub fn sort_by(&mut self, column: NetColumn) {
        self.down = if self.sort == column { !self.down } else { !column.is_text() };
        self.sort = column;
        self.arrange();
    }
    pub fn set_filter(&mut self, filter: String) {
        self.filter = filter;
        self.arrange();
    }
    /// A key while the filter is typed. `false` for one it has no use for.
    pub fn key(&mut self, key: &str, typed: Option<&str>) -> bool {
        let mut filter = self.filter.clone();
        match (key, typed) {
            ("escape", _) if filter.is_empty() => self.typing = false,
            ("escape", _) => filter.clear(),
            ("enter" | "tab", _) => self.typing = false,
            ("backspace", _) => drop(filter.pop()),
            (_, Some(text)) => filter.push_str(text),
            _ => return false,
        }
        self.set_filter(filter);
        true
    }
    pub fn shown(&self) -> impl Iterator<Item = &NetRow> {
        self.shown.iter().map(|&i| &self.rows[i])
    }
    fn arrange(&mut self) {
        let wanted = net_shown(&self.filter).to_lowercase();
        let rows = &self.rows;
        let names: Vec<String> = rows.iter().map(|r| net_shown(&r.name)).collect();
        let fits = |i: usize| names[i].to_lowercase().contains(&wanted) || rows[i].class.to_lowercase().contains(&wanted);
        let mut shown: Vec<usize> = (0..rows.len()).filter(|&i| fits(i)).collect();
        shown.sort_by(|&a, &b| {
            let by_name = by_name(&names[a], &names[b]);
            let (a, b) = (&rows[a], &rows[b]);
            let order = match self.sort {
                Name => std::cmp::Ordering::Equal,
                Class => a.class.cmp(&b.class),
                Pads => a.pads.cmp(&b.pads),
                Vias => a.vias.cmp(&b.vias),
                Tracks => a.tracks.total_cmp(&b.tracks),
                Down => a.down.total_cmp(&b.down),
                Length => a.length().total_cmp(&b.length()),
                Open => a.open.cmp(&b.open),
            };
            let turned = |o: std::cmp::Ordering| if self.down { o.reverse() } else { o };
            // Equals by name, from the top either way.
            turned(order).then_with(|| if self.sort == Name { turned(by_name) } else { by_name })
        });
        self.shown = Rc::new(shown);
    }
}

/// `CH2` before `CH10`.
fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    let digits = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
    while let (Some(&p), Some(&q)) = (x.first(), y.first()) {
        let (m, n) = (digits(x), digits(y));
        let order = if m > 0 && n > 0 {
            let bare = |s: &[u8]| s.iter().position(|c| *c != b'0').map_or(vec![], |i| s[i..].to_vec());
            let (u, v) = (bare(&x[..m]), bare(&y[..n]));
            (x, y) = (&x[m..], &y[n..]);
            u.len().cmp(&v.len()).then(u.cmp(&v))
        } else {
            (x, y) = (&x[1..], &y[1..]);
            p.to_ascii_lowercase().cmp(&q.to_ascii_lowercase())
        };
        if order.is_ne() {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

pub fn render_net_inspector(
    state: &NetInspectorState,
    highlighted: Option<&str>,
    mils: bool,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement + use<> {
    let t = *theme;
    let press = |action: UiAction| {
        let on = on_action.clone();
        move |_: &gpui::MouseDownEvent, window: &mut gpui::Window, cx: &mut gpui::App| on(action.clone(), window, cx)
    };
    let cell = |column: NetColumn| {
        div()
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .when(!column.is_text(), |d| d.justify_end())
            .map(|d| match column.width() {
                Some(w) => d.w(px(w)).flex_shrink_0(),
                None => d.flex_1().min_w_0(),
            })
    };
    let count = if state.shown.len() == state.rows.len() {
        format!("{} nets", state.rows.len())
    } else {
        format!("{} of {} nets", state.shown.len(), state.rows.len())
    };
    let filter = div()
        .id("net-filter")
        .w(px(220.))
        .h(px(22.))
        .px_2()
        .flex()
        .items_center()
        .gap_1()
        .overflow_hidden()
        .whitespace_nowrap()
        .bg(t.bg())
        .border_1()
        .border_color(if state.typing { t.accent() } else { t.line() })
        .cursor_text()
        .text_size(px(11.))
        .on_mouse_down(MouseButton::Left, press(UiAction::FilterNets))
        .child(icon(Icon::Filter).size(px(12.)).text_color(t.dim()))
        .child(match (state.filter.as_str(), state.typing) {
            ("", false) => div().text_color(t.faint()).child("Filter by net or class"),
            (text, typing) => div().text_color(t.text()).child(SharedString::from(format!("{text}{}", if typing { "|" } else { "" }))),
        });
    let head = NetColumn::ALL.map(|c| {
        let sorted = state.sort == c;
        cell(c)
            .id(c.label())
            .h_full()
            .gap_1()
            .cursor_pointer()
            .text_color(if sorted { t.accent() } else { t.dim() })
            .hover(move |s| s.text_color(t.text()))
            .on_mouse_down(MouseButton::Left, press(UiAction::SortNets(c)))
            .child(c.label())
            .when(sorted, |d| {
                d.child(icon(if state.down { Icon::ChevronDown } else { Icon::ChevronUp }).size(px(10.)).text_color(t.accent()))
            })
    });
    let (rows, shown) = (state.rows.clone(), state.shown.clone());
    let (lit, on) = (highlighted.map(str::to_owned), on_action.clone());
    let list = uniform_list("net-rows", shown.len(), move |range, _, _| {
        range
            .map(|i| {
                let r = &rows[shown[i]];
                let selected = lit.as_deref() == Some(r.name.as_str());
                let action = UiAction::HighlightNet((!selected).then(|| r.name.clone()));
                let on = on.clone();
                div()
                    .id(i)
                    .w_full()
                    .h(px(22.))
                    .px_2()
                    .gap_3()
                    .flex()
                    .items_center()
                    .text_size(px(11.))
                    .cursor_pointer()
                    .bg(if selected { t.active() } else { t.panel() })
                    .hover(move |s| s.bg(t.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| on(action.clone(), window, cx))
                    .children(NetColumn::ALL.map(|c| {
                        let mm = |v: f64| if v > 0. { format_coord(v, mils) } else { "-".into() };
                        let (text, color) = match c {
                            Name => (net_shown(&r.name), t.text()),
                            Class => (r.class.clone(), t.dim()),
                            Pads => (r.pads.to_string(), t.dim()),
                            Vias => (r.vias.to_string(), t.dim()),
                            Tracks => (mm(r.tracks), t.dim()),
                            Down => (mm(r.down), t.dim()),
                            Length => (mm(r.length()), t.text()),
                            Open if r.open == 0 => ("-".into(), t.faint()),
                            Open => (r.open.to_string(), t.warn()),
                        };
                        cell(c).text_color(color).child(SharedString::from(text))
                    }))
            })
            .collect()
    });
    div()
        .id("net-inspector")
        .h(px(236.))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(t.panel())
        .border_t_1()
        .border_color(t.line())
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .py_1()
                .bg(t.raise())
                .border_b_1()
                .border_color(t.line())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .whitespace_nowrap()
                        .child(icon(Icon::Nets).size(px(13.)).text_color(t.accent()))
                        .child("Net Inspector"),
                )
                .child(filter)
                .child(div().flex_1().whitespace_nowrap().text_size(px(11.)).text_color(t.dim()).child(SharedString::from(count)))
                .child(
                    div()
                        .id("net-inspector-close")
                        .p(px(3.))
                        .cursor_pointer()
                        .bg(t.bg())
                        .border_1()
                        .border_color(t.line())
                        .hover(move |s| s.bg(t.hover()))
                        .tooltip(tooltip("Close Net Inspector", None, t))
                        .on_mouse_down(MouseButton::Left, press(UiAction::TogglePanel(PanelId::NetInspector)))
                        .child(icon(Icon::Close).size(px(12.)).text_color(t.dim())),
                ),
        )
        .child(
            div()
                .h(px(24.))
                .flex_shrink_0()
                .px_2()
                .gap_3()
                .flex()
                .items_center()
                .text_size(px(11.))
                .border_b_1()
                .border_color(t.line())
                .children(head),
        )
        .when(state.shown.is_empty(), |d| {
            let text = if state.rows.is_empty() { "This board has no nets" } else { "No net or class has this in its name" };
            d.child(div().px_2().py_2().text_size(px(11.)).text_color(t.dim()).child(text))
        })
        .child(list.flex_1().min_h_0())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> NetInspectorState {
        let row = |name: &str, class: &str, pads, tracks| NetRow { name: name.into(), class: class.into(), pads, tracks, ..NetRow::default() };
        let mut s = NetInspectorState::default();
        s.set_rows(vec![row("/CH10", "Analog", 2, 5.), row("GND", "Default", 90, 40.), row("/CH2", "Analog", 2, 9.), row("/ch2", "Default", 3, 0.)]);
        s
    }
    fn names(s: &NetInspectorState) -> Vec<&str> {
        s.shown().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn nets_sort_by_any_column_and_numbers_from_the_largest() {
        let mut s = state();
        assert_eq!(names(&s), ["/CH2", "/ch2", "/CH10", "GND"]);
        s.sort_by(NetColumn::Pads);
        assert_eq!(names(&s), ["GND", "/ch2", "/CH2", "/CH10"]);
        s.sort_by(NetColumn::Pads);
        assert_eq!(names(&s), ["/CH2", "/CH10", "/ch2", "GND"]);
        s.sort_by(NetColumn::Length);
        assert_eq!(names(&s), ["GND", "/CH2", "/CH10", "/ch2"]);
        s.sort_by(NetColumn::Name);
        s.sort_by(NetColumn::Name);
        assert_eq!(names(&s), ["GND", "/CH10", "/ch2", "/CH2"]);
    }

    #[test]
    fn the_filter_finds_nets_and_classes() {
        let mut s = state();
        s.typing = true;
        for c in ["a", "n", "a"] {
            assert!(s.key(c, Some(c)));
        }
        assert_eq!(names(&s), ["/CH2", "/CH10"]);
        // New figures keep the filter.
        s.set_rows(s.rows.to_vec());
        assert_eq!(names(&s).len(), 2);
        s.key("escape", None);
        // A slash of the net's own name is found as it is read, and as the file has it.
        s.set_rows([s.rows.to_vec(), vec![NetRow { name: "/VPP{slash}MCLR".into(), ..NetRow::default() }]].concat());
        for typed in ["vpp/mc", "VPP{slash}M"] {
            s.set_filter(typed.into());
            assert_eq!(names(&s), ["/VPP{slash}MCLR"], "{typed}");
        }
        s.set_filter(String::new());
        s.set_rows(s.rows[..4].to_vec());
        assert!(s.typing && s.filter.is_empty() && names(&s).len() == 4);
        s.key("escape", None);
        assert!(!s.typing);
    }
}
