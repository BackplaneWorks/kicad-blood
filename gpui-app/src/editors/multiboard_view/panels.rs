//! What lies over the sheet: a new connection, the table of pins, and the changes to look through.
use super::{draw::severity, *};
use crate::ui::icons::{Icon, icon, icon_button};
use gpui::{AnyElement, Div, FontWeight, Stateful, div, uniform_list};

const PINS: [(&str, f32); 13] = [
    ("Connection", 1.), ("Type", 0.8), ("From board", 1.4), ("Connector", 0.9), ("Pin", 0.5), ("Net", 1.2), ("", 0.3),
    ("To board", 1.4), ("Connector", 0.9), ("Pin", 0.6), ("Net", 1.2), ("System net", 1.3), ("Status", 1.5),
];
const CHANGES: [(&str, f32); 6] = [("Kind", 1.6), ("Board", 1.2), ("Where", 0.8), ("Before", 1.2), ("After", 1.2), ("What it does", 3.)];

fn cell(share: f32) -> Div {
    let mut d = div().min_w_0().truncate().px_1();
    d.style().flex_grow = Some(share);
    d.style().flex_basis = Some(px(0.).into());
    d
}

impl MultiBoardView {
    pub(super) fn render_panel(&self, p: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (title, wide, body) = match p {
            Panel::Join(j) => ("Add connection".to_owned(), false, self.render_join(j, cx)),
            Panel::Pins(p) => ("Connection manager".to_owned(), true, self.render_pins(p, cx)),
            Panel::SaveAs(_) => ("Save as".to_owned(), false, self.render_save_as(cx)),
            Panel::Changes(c) => {
                let what = if c.push { "Update boards" } else { "Import changes from boards" };
                (format!("{what} ({} change{})", c.actions.len(), if c.actions.len() == 1 { "" } else { "s" }), true, self.render_changes(c, cx))
            }
        };
        let message = self.message.clone().map(|(wrong, text)| {
            div().flex_none().px_3().py_1().flex().items_center().gap_2().border_t_1().border_color(t.line())
                .child(icon(if wrong { Icon::Warning } else { Icon::Info }).text_color(if wrong { t.danger() } else { t.info() }))
                .child(div().min_w_0().child(text))
        });
        let sheet = div()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(t.panel())
            .border_1()
            .border_color(t.rule())
            .map(|d| if wide { d.size_full() } else { d.w(px(if matches!(p, Panel::SaveAs(_)) { 720. } else { 460. })).max_w_full().max_h_full() })
            .child(
                div().h(px(34.)).flex_none().pl_3().pr_1().flex().items_center().border_b_1().border_color(t.line())
                    .child(div().flex_1().text_size(px(13.)).font_weight(FontWeight::BOLD).child(title))
                    .child(icon_button("mb-close", Icon::Close, "Close", "Esc", false, &t).on_click(cx.listener(|this, _, _, cx| {
                        this.commit(cx);
                        this.close_panel(cx);
                    }))),
            )
            .child(body)
            .children(message);
        div()
            .absolute()
            .inset_0()
            .p(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(t.overlay_backdrop())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, window, cx| {
                this.focus.focus(window);
                this.commit(cx);
            }))
            .child(sheet)
            .into_any_element()
    }

    fn render_join(&self, j: &Joining, cx: &mut Context<Self>) -> Div {
        let boards: Vec<SharedString> = self.s.modules.iter().map(|m| if m.title.is_empty() || m.title == m.id { m.id.clone() } else { format!("{}: {}", m.id, m.title) }.into()).collect();
        let entries = |i: usize| -> Vec<SharedString> {
            self.s.modules.get(i).map(|m| m.entries.iter().map(|e| format!("{} ({} pins)", e.reference, e.pins.len()).into()).collect()).unwrap_or_default()
        };
        fn set(this: &mut MultiBoardView, f: impl FnOnce(&mut Joining)) {
            if let Some(Panel::Join(j)) = this.panels.last_mut() {
                f(j);
            }
        }
        // Another board starts at its first connector.
        let first = |this: &MultiBoardView, i: usize| (i, (!this.s.modules[i].entries.is_empty()).then_some(0));
        div()
            .p_3()
            .gap_2()
            .flex()
            .flex_col()
            .child(self.line("From board", self.choice("mb-j0", boards.clone(), Some(j.from.0), "", move |this, i, _| { let v = first(this, i); set(this, |j| j.from = v) }, cx)))
            .child(self.line("Connector", self.choice("mb-j1", entries(j.from.0), j.from.1, "This board has none", |this, i, _| set(this, |j| j.from.1 = Some(i)), cx)))
            .child(self.line("To board", self.choice("mb-j2", boards, Some(j.to.0), "", move |this, i, _| { let v = first(this, i); set(this, |j| j.to = v) }, cx)))
            .child(self.line("Connector", self.choice("mb-j3", entries(j.to.0), j.to.1, "This board has none", |this, i, _| set(this, |j| j.to.1 = Some(i)), cx)))
            .child(self.line("Type", self.choice("mb-j4", KINDS.iter().map(|k| k.1.into()).collect(), Some(j.kind), "", |this, i, _| set(this, |j| j.kind = i), cx)))
            .child(self.line("Label", self.field("mb-j5", Field::NewLabel, "named after the connectors", cx)))
            .child(
                div().pt_2().flex().justify_end().gap_2()
                    .child(self.button("mb-j-cancel", Icon::Close, "Cancel", false, true).on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))))
                    .child(self.button("mb-j-add", Icon::Check, "Add", true, true).on_click(cx.listener(|this, _, _, cx| this.join(cx)))),
            )
    }

    fn render_save_as(&self, cx: &mut Context<Self>) -> Div {
        div()
            .p_3()
            .gap_2()
            .flex()
            .flex_col()
            .child(self.line("File", self.field("mb-sa-path", Field::SavePath, "", cx)))
            .child(div().text_color(self.theme.dim()).child("The boards stay where they are; the new file names the same ones."))
            .child(
                div().pt_2().flex().justify_end().gap_2()
                    .child(self.button("mb-sa-cancel", Icon::Close, "Cancel", false, true).on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))))
                    .child(self.button("mb-sa-save", Icon::SaveAs, "Save", true, true).on_click(cx.listener(|this, _, _, cx| this.save_as_typed(cx)))),
            )
    }

    fn heads(&self, of: &[(&'static str, f32)]) -> Div {
        let t = self.theme;
        div().h(px(26.)).flex_none().px_2().flex().items_center().bg(t.raise()).border_b_1().border_color(t.line()).text_color(t.dim())
            .children(of.iter().map(|(name, share)| cell(*share).child(*name)))
    }

    fn render_pins(&self, p: &Pins, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut filters: Vec<SharedString> = vec!["All connections".into(), "Conflicts and errors".into()];
        filters.extend(self.s.connections.iter().map(|c| if c.label.is_empty() { c.id.clone() } else { format!("{} ({})", c.id, c.label) }.into()));
        let rows = self.rows(p.filter);
        let n = rows.len();
        let all: usize = self.s.connections.iter().map(|c| c.pins.len()).sum();
        let table = uniform_list("mb-pins-list", n, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            let rows: Vec<_> = rows.get(range).unwrap_or_default().to_vec();
            rows.into_iter().filter(|(i, k)| this.s.connections.get(*i).is_some_and(|c| *k < c.pins.len())).map(|(i, k)| this.render_pin(i, k, cx)).collect::<Vec<_>>()
        }));
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div().h(px(38.)).flex_none().px_2().gap_2().flex().items_center()
                    .child(div().w(px(260.)).flex().child(self.choice("mb-filter", filters, Some(p.filter), "", |this, i, _| if let Some(p) = this.pins() {
                        p.filter = i;
                        p.chosen.clear();
                    }, cx)))
                    .child(self.button("mb-swap", Icon::Redraw, "Swap pins", false, true).on_click(cx.listener(|this, _, _, cx| this.swap_pins(cx))))
                    .child(self.button("mb-reverse", Icon::MirrorVertical, "Reverse pinout", false, true).on_click(cx.listener(|this, _, _, cx| this.reverse_pins(cx))))
                    .child(self.button("mb-import-2", Icon::UpdateSchematic, "Import changes", false, true).on_click(cx.listener(|this, _, _, cx| this.open_changes(false, cx))))
                    .child(self.button("mb-push-2", Icon::UpdatePcb, "Update boards", false, true).on_click(cx.listener(|this, _, _, cx| this.open_changes(true, cx))))
                    .child(div().flex_1())
                    .child(div().truncate().text_color(t.dim()).child(format!("{n} of {all} pins"))),
            )
            .child(self.heads(&PINS))
            .child(div().flex_1().min_h_0().child(table.size_full()))
            .child(div().h(px(24.)).flex_none().px_2().text_color(t.dim()).child("Click the pin on the other board, or the system net, to change it. Select two rows with Ctrl to swap their pins."))
            .child(div().h(px(150.)).flex_none().flex().flex_col().border_t_1().border_color(t.line()).child(self.render_findings("mb-findings-2", cx)))
    }

    fn render_pin(&self, i: usize, k: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let (c, p) = (&self.s.connections[i], &self.s.connections[i].pins[k]);
        let on = self.panels.iter().any(|p| matches!(p, Panel::Pins(p) if p.chosen.contains(&(i, k))));
        let bad = self.checks.as_ref().and_then(|o| o.of_pins(&c.id, &p.from_pin, &p.to_pin));
        let share = |n: usize| cell(PINS[n].1);
        let edit = |n: usize, f: Field, cx: &mut Context<Self>| share(n).flex().child(self.field((if n == 9 { "mb-to" } else { "mb-sys" }, i << 20 | k), f, "", cx).h(px(22.)));
        div()
            .id(("mb-pin", i << 20 | k))
            .h(px(26.))
            .w_full()
            .px_2()
            .flex()
            .items_center()
            .when(on, |d| d.bg(t.active()))
            .when(!on && self.lit.pins.contains(&(i, k)), |d| d.bg(t.raise()).text_color(t.accent()))
            .when(!on, |d| d.hover(move |s| s.bg(t.hover())))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                let Some(p) = this.pins() else { return };
                if !(e.modifiers.secondary() || e.modifiers.shift) {
                    p.chosen = [(i, k)].into();
                } else if !p.chosen.remove(&(i, k)) {
                    p.chosen.insert((i, k));
                }
                let events = lit::of_link(&this.s, i, Some(k));
                this.point_at(events, cx);
            }))
            .child(share(0).child(c.id.clone()))
            .child(share(1).child(c.kind.clone()))
            .child(share(2).child(c.from_module.clone()))
            .child(share(3).child(c.from_entry.clone()))
            .child(share(4).child(p.from_pin.clone()))
            .child(share(5).child(p.from_net.clone()))
            .child(share(6).child(icon(if p.swapped { Icon::Redraw } else { Icon::Link }).size(px(12.)).text_color(if p.swapped { t.accent() } else { t.faint() })))
            .child(share(7).child(c.to_module.clone()))
            .child(share(8).child(c.to_entry.clone()))
            .child(edit(9, Field::ToPin(i, k), cx))
            .child(share(10).child(p.to_net.clone()))
            .child(edit(11, Field::SystemNet(i, k), cx))
            .child(match bad {
                Some(v) => share(12).text_color(severity(&v.severity, &t)).child(rule(v)),
                None => share(12).text_color(t.dim()).child(if self.checks.is_some() { "OK" } else { "" }),
            })
    }

    fn render_changes(&self, c: &Changes, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        fn all(on: bool) -> impl Fn(&mut MultiBoardView, &gpui::ClickEvent, &mut Window, &mut Context<MultiBoardView>) {
            move |this, _, _, cx| {
                if let Some(Panel::Changes(c)) = this.panels.last_mut() {
                    c.on.fill(on);
                }
                cx.notify();
            }
        }
        let chosen = c.on.iter().filter(|o| **o).count();
        let list = uniform_list("mb-changes", c.actions.len(), cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
            let t = this.theme;
            let Some(Panel::Changes(c)) = this.panels.last() else { return vec![] };
            range.filter_map(|i| Some((i, c.actions.get(i)?, *c.on.get(i)?))).map(|(i, a, on)| {
                let texts = [&a.category, &a.module, &a.target, &a.old_value, &a.new_value, &a.description];
                div()
                    .id(("mb-change", i))
                    .h(px(26.))
                    .w_full()
                    .px_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover()))
                    .child(
                        div().size(px(14.)).mr_2().flex_none().flex().items_center().justify_center().border_1().border_color(if on { t.accent() } else { t.rule() })
                            .when(on, |d| d.child(icon(Icon::Check).size(px(12.)).text_color(t.accent()))),
                    )
                    .children(texts.into_iter().enumerate().map(|(n, text)| {
                        cell(CHANGES[n].1).when(n == 4, |d| d.font_weight(FontWeight::BOLD)).when(!on, |d| d.text_color(t.faint())).child(text.clone())
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Panel::Changes(c)) = this.panels.last_mut() {
                            c.on[i] ^= true;
                        }
                        cx.notify();
                    }))
            }).collect::<Vec<_>>()
        }));
        let note = if c.push { "This writes the board files. They must be saved, and Undo here does not undo it there." } else { "This changes the schematic here. One Undo takes it back." };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.heads(&CHANGES).pl(px(30.)))
            .child(div().flex_1().min_h_0().child(list.size_full()))
            .child(
                div().h(px(44.)).flex_none().px_2().gap_2().flex().items_center().border_t_1().border_color(t.line())
                    .child(self.button("mb-all", Icon::Check, "Select all", false, true).on_click(cx.listener(all(true))))
                    .child(self.button("mb-none", Icon::Minus, "Select none", false, true).on_click(cx.listener(all(false))))
                    .child(div().flex_1().min_w_0().truncate().text_color(t.dim()).child(note))
                    .child(self.button("mb-cancel", Icon::Close, "Cancel", false, true).on_click(cx.listener(|this, _, _, cx| this.close_panel(cx))))
                    .child(self.button("mb-apply", Icon::Check, "Apply selected", true, chosen > 0 && !self.busy).on_click(cx.listener(|this, _, _, cx| this.apply_changes(cx)))),
            )
    }
}
