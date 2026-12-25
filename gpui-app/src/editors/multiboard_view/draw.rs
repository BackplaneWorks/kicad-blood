//! The sheet of the multi-board view: grid, boards, connections, the bar above, the side panel and the findings below.
use super::{layout::{ROW, TITLE, ends, height, port, route, row}, *};
use crate::ui::icons::{Icon, icon, icon_button};
use gpui::{AnyElement, Div, FontWeight, PathBuilder, Render, Rgba, Stateful, canvas, div, fill, point, rgb, size, uniform_list};

/// Below this width the side panel would leave the sheet too little.
const NARROW: f32 = 600.;
const GREEN: u32 = 0x10b981;

/// The colour, width and inner line of a kind of connection: colour, width, dashes.
fn look(kind: &str, t: &Theme) -> (Rgba, f32, Option<(u32, f32, &'static [f32])>) {
    match kind {
        "wire" => (t.accent(), 2., None),
        "cable" => (rgb(0xd97706), 5.5, Some((0xfef3c7, 2., &[6., 4.]))),
        "harness" => (rgb(0x7c3aed), 6.5, Some((0xede9fe, 2., &[2., 4., 8., 4.]))),
        _ => (rgb(0x059669), 4.5, Some((0xa7f3d0, 1.2, &[]))),
    }
}

fn stroke(points: &[XY], origin: Point<Pixels>, width: f32, dashes: &[f32], color: Rgba, window: &mut Window) {
    let mut b = PathBuilder::stroke(px(width));
    if !dashes.is_empty() {
        b = b.dash_array(&dashes.iter().map(|d| px(*d)).collect::<Vec<_>>());
    }
    for (i, p) in points.iter().enumerate() {
        let p = point(origin.x + px(p[0] as f32), origin.y + px(p[1] as f32));
        if i == 0 { b.move_to(p) } else { b.line_to(p) }
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// A box of the sheet, in the area's pixels.
fn boxed([x, y]: XY, w: f64, h: f64) -> Div {
    div().absolute().left(px(x as f32)).top(px(y as f32)).w(px(w.max(0.) as f32)).h(px(h.max(0.) as f32))
}

fn dot([x, y]: XY, r: f64, color: Rgba, edge: Rgba) -> Div {
    boxed([x - r, y - r], 2. * r, 2. * r).rounded_full().bg(color).border_1().border_color(edge)
}

/// The text with its caret, or all of it lit when it is selected.
pub(in crate::editors) fn typed(text: &TextBox, t: &Theme) -> Div {
    let whole = !text.selected().is_empty();
    let shown = if whole { text.text.clone() } else {
        let (a, b) = text.text.split_at(text.caret);
        format!("{a}│{b}")
    };
    div().w_full().overflow_hidden().whitespace_nowrap().text_color(t.text()).when(whole, |d| d.bg(t.active())).child(SharedString::from(shown))
}

impl MultiBoardView {
    /// What is typed or chosen: a box with the value, which a click opens.
    pub(super) fn field(&self, id: impl Into<gpui::ElementId>, f: Field, empty: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let now = self.typing.as_ref().filter(|x| x.0 == f).map(|x| typed(&x.1, &t));
        let value = self.value(&f);
        let faint = value.is_empty();
        let shown = if faint { empty.to_owned() } else { value };
        div()
            .id(id)
            .h(px(24.))
            .min_w_0()
            .flex_1()
            .px_2()
            .flex()
            .items_center()
            .bg(t.bg())
            .border_1()
            .border_color(if now.is_some() { t.accent() } else { t.line() })
            .cursor_text()
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                this.focus.focus(window);
                this.begin(f.clone(), cx);
                cx.stop_propagation();
            }))
            .child(now.unwrap_or_else(|| div().truncate().when(faint, |d| d.text_color(t.faint())).child(shown)))
    }

    /// A box that opens a list to choose from.
    pub(super) fn choice(
        &self,
        id: impl Into<gpui::ElementId>,
        options: Vec<SharedString>,
        current: Option<usize>,
        empty: &str,
        pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let shown = current.and_then(|i| options.get(i).cloned());
        let faint = shown.is_none();
        let pick: Rc<dyn Fn(&mut Self, usize, &mut Context<Self>)> = Rc::new(pick);
        div()
            .id(id)
            .h(px(24.))
            .min_w_0()
            .flex_1()
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .bg(t.bg())
            .border_1()
            .border_color(t.line())
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover()))
            .child(div().flex_1().truncate().when(faint, |d| d.text_color(t.faint())).child(shown.unwrap_or_else(|| empty.to_owned().into())))
            .child(icon(Icon::ChevronDown).size(px(12.)).text_color(t.dim()))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                this.commit(cx);
                if !options.is_empty() {
                    this.menu = Some(Menu { at: e.position(), options: options.clone(), current, pick: pick.clone() });
                }
                cx.notify();
            }))
    }

    pub(super) fn button(&self, id: impl Into<gpui::ElementId>, glyph: Icon, label: &'static str, primary: bool, able: bool) -> Stateful<Div> {
        let t = self.theme;
        let ink = if !able { t.faint() } else if primary { t.on_accent() } else { t.text() };
        div()
            .id(id)
            .h(px(26.))
            .px_2()
            .gap_1()
            .flex()
            .flex_none()
            .items_center()
            .whitespace_nowrap()
            .border_1()
            .border_color(if primary && able { t.accent() } else { t.line() })
            .bg(if primary && able { t.accent() } else { t.raise() })
            .text_color(ink)
            .when(able, |d| d.cursor_pointer().when(!primary, |d| d.hover(move |s| s.bg(t.hover()))))
            .child(icon(glyph).size(px(13.)).text_color(ink))
            .child(label)
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let gap = || div().w(px(1.)).h(px(18.)).mx_1().flex_none().bg(t.line());
        div()
            .h(px(36.))
            .flex_none()
            .px_2()
            .gap(px(2.))
            .flex()
            .items_center()
            .overflow_hidden()
            .bg(t.panel())
            .border_b_1()
            .border_color(t.line())
            .child(icon_button("mb-save", Icon::Save, "Save", "Ctrl+S", false, &t).on_click(cx.listener(|this, _, _, cx| drop(this.save(cx)))))
            .child(icon_button("mb-save-as", Icon::SaveAs, "Save as", "Ctrl+Shift+S", false, &t).on_click(cx.listener(|this, _, w, cx| {
                this.focus.focus(w);
                this.ask_save_as(cx);
            })))
            .child(icon_button("mb-reload", Icon::Refresh, "Reload from disk", "", false, &t).on_click(cx.listener(|this, _, _, cx| this.reload(cx))))
            .child(icon_button("mb-undo", Icon::Undo, "Undo", "Ctrl+Z", false, &t).on_click(cx.listener(|this, _, _, cx| this.undo(cx))))
            .child(icon_button("mb-redo", Icon::Redo, "Redo", "Ctrl+Y", false, &t).on_click(cx.listener(|this, _, _, cx| this.redo(cx))))
            .child(gap())
            .child(icon_button("mb-add", Icon::Pcb, "Add board", "A", false, &t).on_click(cx.listener(|this, _, w, cx| this.add_board(w, cx))))
            .child(icon_button("mb-join", Icon::Link, "Add connection", "C", false, &t).on_click(cx.listener(|this, _, _, cx| this.start_joining(None, None, cx))))
            .child(icon_button("mb-delete", Icon::Delete, "Delete", "Del", false, &t).on_click(cx.listener(|this, _, _, cx| this.delete(cx))))
            .child(gap())
            .child(icon_button("mb-pins", Icon::Table, "Connection manager", "T", false, &t).on_click(cx.listener(|this, _, _, cx| this.open_pins(None, cx))))
            .child(icon_button("mb-import", Icon::UpdateSchematic, "Import changes from boards", "Shift+F8", false, &t).on_click(cx.listener(|this, _, _, cx| this.open_changes(false, cx))))
            .child(icon_button("mb-push", Icon::UpdatePcb, "Update boards", "F8", false, &t).on_click(cx.listener(|this, _, _, cx| this.open_changes(true, cx))))
            .child(icon_button("mb-erc", Icon::Erc, "Checks across boards", "", self.results, &t).on_click(cx.listener(|this, _, _, cx| {
                this.results ^= true;
                this.check(cx);
                cx.notify();
            })))
            .child(gap())
            .child(icon_button("mb-assembly", Icon::View3d, "Open 3D assembly", "3", false, &t).on_click(cx.listener(|this, _, _, cx| this.open_assembly(cx))))
            .child(icon_button("mb-fit", Icon::ZoomFit, "Fit", "F", false, &t).on_click(cx.listener(|this, _, _, cx| this.fit(cx))))
            .child(div().flex_1())
            .child(div().truncate().text_color(t.dim()).child(self.s.title.clone()))
    }

    fn render_board(&self, index: usize) -> Div {
        let (t, z, m) = (self.theme, self.eye.zoom, &self.s.modules[index]);
        let on = self.picked == Picked::Module(m.id.clone());
        let stale = self.checks.as_ref().is_some_and(|c| c.stale(&m.id));
        let at = self.eye.to(m.at);
        let (w, h) = (m.size[0] * z, height(m) * z);
        let ink = if on { t.on_accent() } else { t.text() };
        // A line of text that the zoom leaves no room for is not drawn.
        let line = |room: f64, text: String, small: bool, color: Rgba| {
            (room >= 13.).then(|| div().h(px(16.)).truncate().text_size(px(if small { 10.5 } else { 12. })).text_color(color).child(text))
        };
        let name = if m.title.is_empty() { &m.id } else { &m.title };
        let file = Path::new(&m.pcb.replace('\\', "/")).file_name().unwrap_or_default().to_string_lossy().into_owned();
        let head = TITLE * z;
        let title = div()
            .w_full()
            .h(px(head as f32))
            .px_2()
            .pt(px(2.))
            .overflow_hidden()
            .bg(if on { t.accent() } else { t.raise() })
            .children(line(head, format!("{}{name}", if stale { "[Stale] " } else { "" }), false, ink).map(|d| d.font_weight(FontWeight::BOLD)))
            .children(line(head - 18., format!("{file}  |  {:.0}×{:.0} mm", m.board[0], m.board[1]), true, if on { ink } else { t.dim() }));
        let rows = m.entries.iter().enumerate().map(|(k, e)| {
            let high = ROW * z;
            let what = if e.value.is_empty() { &e.footprint } else { &e.value };
            // Inside the board's box, whose border takes a pixel.
            boxed([8., (row(m, k) - m.at[1]) * z - high / 2.], w - 18., high)
                .px(px(6.))
                .overflow_hidden()
                .bg(if self.lit.entries.contains(&(index, k)) { t.active() } else { t.bg() })
                .border_1()
                .border_color(if self.lit.entries.contains(&(index, k)) { t.accent() } else { t.line() })
                .children(line(high - 2., format!("{} ({}P)", e.reference, e.pins.len()), false, t.text()).map(|d| d.font_weight(FontWeight::BOLD)))
                .children(line(high - 18., format!("{what} [{}]", e.side), true, t.dim()))
        });
        boxed(at, w, h)
            .overflow_hidden()
            .bg(t.panel())
            .border_1()
            .border_color(if on { t.accent() } else if stale { t.warn() } else { t.rule() })
            .child(title)
            .children(rows)
    }

    /// The dots at the connectors: green where a connection leaves.
    fn render_ports(&self) -> Vec<Div> {
        let t = self.theme;
        let mut used = BTreeSet::new();
        for e in self.s.connections.iter().filter_map(|c| ends(&self.s, c)) {
            used.extend([e.from, e.to]);
        }
        let mut out = vec![];
        for (i, m) in self.s.modules.iter().enumerate() {
            for k in 0..m.entries.len() {
                let [left, right] = [false, true].map(|r| used.contains(&(i, k, r)));
                for (r, _) in [(false, left), (true, right)].into_iter().filter(|s| s.1) {
                    out.push(dot(self.eye.to(port(m, k, r)), 5., rgb(GREEN), t.text()));
                }
                if !left && !right {
                    out.push(dot(self.eye.to(port(m, k, true)), 4., t.rule(), t.text()));
                }
            }
        }
        out
    }

    /// The names of the connections, each in a box of its own beside its line. A click takes the connection.
    fn render_labels(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let [wide, high] = self.size();
        let mut taken: Vec<layout::Label> = vec![];
        let mut out = vec![];
        for (i, c) in self.s.connections.iter().enumerate() {
            let bad = self.checks.as_ref().map_or(0, |o| o.of_link(&c.id));
            let name = if c.label.is_empty() { &c.id } else { &c.label };
            let text = format!("{name}{}", if bad > 0 { format!(" ({bad} ERC)") } else { String::new() });
            let Some(l) = layout::label(&self.s, i, &self.eye, text.chars().count(), [wide, high], &taken) else { continue };
            let on = self.picked == Picked::Link(c.id.clone());
            let id = c.id.clone();
            out.push(
                boxed([l[0], l[1]], l[2] - l[0], l[3] - l[1])
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(t.panel())
                    .border_1()
                    .border_color(if on { t.accent() } else if bad > 0 { t.danger() } else { t.rule() })
                    .text_size(px(11.))
                    .text_color(if bad > 0 { t.danger() } else { t.text() })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                        this.focus.focus(window);
                        this.commit(cx);
                        this.picked = Picked::Link(id.clone());
                        this.point_at(lit::Aim::Link(id.clone()), cx);
                        if e.click_count == 2 {
                            this.open_pins(Some(&id), cx);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(div().truncate().child(text))
                    .into_any_element(),
            );
            taken.push(l);
        }
        out
    }

    fn render_sheet(&self, cx: &mut Context<Self>) -> Div {
        let (t, eye, area, view) = (self.theme, self.eye, self.area.clone(), cx.entity());
        let grid = canvas(
            move |bounds, _, cx| {
                if area.get() != bounds {
                    let resized = area.get().size != bounds.size;
                    area.set(bounds);
                    let view = view.clone();
                    cx.defer(move |cx| view.update(cx, |v, cx| if resized && v.fitted { v.fit(cx) } else { cx.notify() }));
                }
            },
            move |bounds, _, window, _| {
                let step = 10. * eye.zoom;
                if step < 12. {
                    return;
                }
                let line = Rgba { a: 0.45, ..t.line() };
                let [w, h] = [f32::from(bounds.size.width) as f64, f32::from(bounds.size.height) as f64];
                let mut x = eye.pan[0].rem_euclid(step);
                while x < w {
                    window.paint_quad(fill(Bounds::new(point(bounds.origin.x + px(x as f32), bounds.origin.y), size(px(1.), bounds.size.height)), line));
                    x += step;
                }
                let mut y = eye.pan[1].rem_euclid(step);
                while y < h {
                    window.paint_quad(fill(Bounds::new(point(bounds.origin.x, bounds.origin.y + px(y as f32)), size(bounds.size.width, px(1.))), line));
                    y += step;
                }
            },
        );
        let mut lines: Vec<(Vec<XY>, f32, Vec<f32>, Rgba)> = vec![];
        for (i, c) in self.s.connections.iter().enumerate() {
            let Some(points) = route(&self.s, i, &eye) else { continue };
            let (color, width, inner) = look(&c.kind, &t);
            let on = self.picked == Picked::Link(c.id.clone()) || self.lit.links.contains(&i);
            if on {
                lines.push((points.to_vec(), width + 5., vec![], Rgba { a: 0.45, ..t.accent() }));
            }
            lines.push((points.to_vec(), if on { width + 1.5 } else { width }, vec![], color));
            if let Some((color, width, dashes)) = inner {
                lines.push((points.to_vec(), width, dashes.to_vec(), rgb(color)));
            }
        }
        if let Some(Drag::Link { from: (i, k), to }) = self.drag {
            let right = to[0] >= eye.to(self.s.modules[i].at)[0] + self.s.modules[i].size[0] * eye.zoom / 2.;
            lines.push((vec![eye.to(port(&self.s.modules[i], k, right)), to], 2., vec![5., 4.], t.accent()));
        }
        let wires = canvas(|_, _, _| {}, move |bounds, _, window, _| {
            for (points, width, dashes, color) in &lines {
                stroke(points, bounds.origin, *width, dashes, *color, window);
            }
        });
        let empty = self.s.modules.is_empty().then(|| {
            div().absolute().inset_0().px_3().flex().flex_col().gap_2().items_center().justify_center().text_center().text_color(t.dim())
                .child("No boards yet")
                .child(div().max_w_full().child("Press A to add a board or project"))
        });
        let message = self.message.clone().map(|(wrong, text)| {
            div().absolute().left_2().right_2().bottom_2().px_2().py_1().flex().items_center().gap_2().bg(t.raise()).border_1()
                .border_color(if wrong { t.danger() } else { t.line() })
                .child(icon(if wrong { Icon::Warning } else { Icon::Info }).text_color(if wrong { t.danger() } else { t.info() }))
                .child(div().min_w_0().child(text))
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(t.canvas_bg())
            .child(grid.absolute().size_full())
            .children((0..self.s.modules.len()).map(|i| self.render_board(i)))
            .child(wires.absolute().size_full())
            .children(self.render_ports())
            .children(self.render_labels(cx))
            .children(empty)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_scroll_wheel(cx.listener(Self::scroll))
            .children(message)
    }

    pub(super) fn line(&self, label: &'static str, value: impl IntoElement) -> Div {
        div().flex().flex_none().items_center().gap_2().min_h(px(24.)).child(div().w(px(84.)).flex_none().text_color(self.theme.dim()).child(label)).child(value)
    }

    fn render_side(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let said = |text: String| div().flex_1().min_w_0().child(text);
        let head = |text: String| div().flex_none().text_size(px(13.)).font_weight(FontWeight::BOLD).child(text);
        let side = div()
            .id("mb-side")
            .map(|d| if self.narrow { d.w_full().h(gpui::relative(0.35)).border_t_1() } else { d.w(gpui::relative(0.3)).min_w(px(230.)).max_w(px(330.)).h_full().border_l_1() })
            .flex_none()
            .p_3()
            .gap_2()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(t.panel())
            .border_color(t.line());
        match &self.picked {
            Picked::Module(id) => {
                let Some(m) = self.s.module_index(id).map(|i| &self.s.modules[i]) else { return side };
                let open = |id: &'static str, glyph, label, rel: String, what: &'static str, cx: &mut Context<Self>| {
                    self.button(id, glyph, label, false, !rel.is_empty()).on_click(cx.listener(move |this, _, _, cx| this.open_file(&rel, what, true, cx)))
                };
                let entries = m.entries.iter().map(|e| {
                    let what = if e.value.is_empty() { &e.footprint } else { &e.value };
                    let pins = e.pins.chunks(2).map(|two| {
                        div().flex().gap_2().text_size(px(11.)).text_color(t.dim()).children(two.iter().map(|p| {
                            div().flex_1().min_w_0().truncate().child(format!("{}: {}", p.number, if p.net.is_empty() { "NC" } else { &p.net }))
                        }))
                    });
                    div().flex_none().pt_2().border_t_1().border_color(t.line())
                        .child(div().font_weight(FontWeight::BOLD).child(format!("{}  {what}", e.reference)))
                        .child(div().text_color(t.dim()).child(format!("{} pins, {}, at {:.2}, {:.2} mm", e.pins.len(), e.side, e.x, e.y)))
                        .children(pins)
                });
                side.child(head(m.id.clone()))
                    .child(self.line("Title", self.field("mb-title", Field::ModuleTitle(id.clone()), "none", cx)))
                    .child(self.line("Project", said(m.project.clone())))
                    .child(self.line("Board", said(m.pcb.clone())))
                    .child(self.line("Size", said(format!("{} × {} × {} mm", trim(m.board[0]), trim(m.board[1]), trim(m.board[2])))))
                    .child(div().flex().flex_none().flex_wrap().gap_2()
                        .child(open("mb-open-sch", Icon::Schematic, "Open schematic", m.schematic.clone(), "schematic", cx))
                        .child(open("mb-open-pcb", Icon::Pcb, "Open board", m.pcb.clone(), "board", cx)))
                    .child(div().flex_none().text_color(t.dim()).child(format!("{} connectors", m.entries.len())))
                    .children(entries)
            }
            Picked::Link(id) => {
                let Some(c) = self.s.connection_index(id).map(|i| &self.s.connections[i]) else { return side };
                let kind = KINDS.iter().position(|k| k.0 == c.kind);
                let (link, table) = (id.clone(), id.clone());
                let kinds = self.choice("mb-kind", KINDS.iter().map(|k| k.1.into()).collect(), kind, "", move |this, i, cx| {
                    let id = link.clone();
                    this.change(cx, |s| {
                        let at = s.connection_index(&id).ok_or("The connection is gone")?;
                        s.connections[at].kind = KINDS[i].0.into();
                        Ok(())
                    });
                }, cx);
                let bad: Vec<_> = self.checks.iter().flat_map(|k| &k.erc.violations).filter(|v| v.connection == *id).collect();
                side.child(head(c.id.clone()))
                    .child(self.line("Label", self.field("mb-label", Field::Label(id.clone()), "none", cx)))
                    .child(self.line("Type", kinds))
                    .child(self.line("From", said(format!("{}, {}", c.from_module, c.from_entry))))
                    .child(self.line("To", said(format!("{}, {}", c.to_module, c.to_entry))))
                    .child(self.line("Length (mm)", self.field("mb-length", Field::Length(id.clone()), "not given", cx)))
                    .child(self.line("Wire gauge", self.field("mb-gauge", Field::Gauge(id.clone()), "not given", cx)))
                    .child(self.line("Pins", said(format!("{} joined", c.pins.len()))))
                    .child(div().flex().flex_none().child(self.button("mb-link-pins", Icon::Table, "Edit pins", false, true)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_pins(Some(&table), cx)))))
                    .children(bad.into_iter().map(|v| {
                        div().flex_none().pt_2().border_t_1().border_color(t.line())
                            .child(div().text_color(severity(&v.severity, &t)).child(rule(v)))
                            .child(v.message.clone())
                    }))
            }
            Picked::None => side
                .child(head("Whole system".into()))
                .child(self.line("Title", self.field("mb-system", Field::Title, "none", cx)))
                .child(self.line("Boards", said(self.s.modules.len().to_string())))
                .child(self.line("Connections", said(self.s.connections.len().to_string())))
                .child(self.line("Assembly", said(if self.s.assembly.is_empty() { "none".into() } else { self.s.assembly.clone() })))
                .child(div().text_color(t.dim()).child("Drag from the dot of a connector to another connector to join them. Double-click a board to open it.")),
        }
    }

    /// The findings of the checks, one a row. A click shows what a row is about.
    pub(super) fn render_findings(&self, id: &'static str, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let n = self.checks.as_ref().map_or(0, |c| c.erc.violations.len());
        if n == 0 {
            let text = match &self.checks {
                None if self.checking => "Checking…",
                None => "Not checked",
                Some(_) => "Nothing found",
            };
            return div().flex_1().min_h_0().p_2().text_color(t.dim()).child(text);
        }
        let rows = uniform_list(id, n, cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
            let t = this.theme;
            let found = this.checks.iter().flat_map(|c| &c.erc.violations).enumerate().skip(range.start).take(range.len());
            found.map(|(i, v)| {
                div()
                    .id((id, i))
                    .h(px(24.))
                    .w_full()
                    .px_2()
                    .gap_2()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.hover()))
                    .child(div().w(px(64.)).flex_none().text_color(severity(&v.severity, &t)).child(v.severity.clone()))
                    .child(div().w(px(150.)).flex_none().truncate().child(rule(v)))
                    .child(div().flex_1().min_w_0().truncate().child(v.message.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| this.show_finding(i, cx)))
            }).collect::<Vec<_>>()
        }));
        div().flex_1().min_h_0().child(rows.size_full())
    }

    fn status(&self) -> String {
        let n = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let checks = match &self.checks {
            _ if self.checking => "Checking…".into(),
            None => "Not checked".into(),
            Some(c) => format!("{}, {}", n(c.count("error"), "error"), n(c.count("warning"), "warning")),
        };
        format!("{}   {}   {checks}", n(self.s.modules.len(), "board"), n(self.s.connections.len(), "connection"))
    }

    fn render_menu(&self, m: &Menu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let rows = m.options.iter().enumerate().map(|(i, label)| {
            let pick = m.pick.clone();
            div()
                .id(("mb-option", i))
                .h(px(24.))
                .px_2()
                .gap_2()
                .flex()
                .flex_none()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(t.hover()))
                .child(div().w(px(12.)).when(m.current == Some(i), |d| d.child(icon(Icon::Check).size(px(12.)).text_color(t.accent()))))
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    pick(this, i, cx);
                    cx.notify();
                }))
        });
        let list = div()
            .id("mb-menu")
            .occlude()
            .min_w(px(160.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .py_1()
            .bg(t.raise())
            .border_1()
            .border_color(t.rule())
            .text_color(t.text())
            .text_size(px(12.))
            .children(rows)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        gpui::deferred(gpui::anchored().position(m.at + point(px(0.), px(12.))).snap_to_window().child(list)).with_priority(2)
    }
}

/// A number without the zeros at its end.
fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub(super) fn severity(s: &str, t: &Theme) -> Rgba {
    match s {
        "error" => t.danger(),
        "warning" => t.warn(),
        _ => t.info(),
    }
}

impl Render for MultiBoardView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let results = self.results.then(|| {
            div().h(px(150.)).flex_none().flex().flex_col().bg(t.panel()).border_t_1().border_color(t.line()).child(self.render_findings("mb-findings", cx))
        });
        let middle = div().flex_1().min_w_0().min_h_0().flex().flex_col().child(self.render_sheet(cx)).children(results);
        let (narrow, view) = (self.narrow, cx.entity());
        let measure = canvas(
            move |b, _, cx| {
                let now = f32::from(b.size.width) < NARROW;
                if now != narrow {
                    cx.defer(move |cx| view.update(cx, |v, cx| {
                        v.narrow = now;
                        cx.notify();
                    }));
                }
            },
            |_, _, _, _| {},
        );
        let panel = self.panels.last().map(|p| self.render_panel(p, cx));
        let menu = self.menu.as_ref().map(|m| self.render_menu(m, cx));
        let ime_focus = self.focus.clone();
        let ime_entity = cx.entity();
        let ime_hook = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                window.handle_input(
                    &ime_focus,
                    gpui::ElementInputHandler::new(bounds, ime_entity.clone()),
                    cx,
                );
            },
        );
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(ime_hook.absolute().size_full())
            .child(measure.absolute().size_full())
            .child(self.render_bar(cx))
            .child(div().flex().map(|d| if narrow { d.flex_col() } else { d }).flex_1().min_h_0().child(middle).child(self.render_side(cx)))
            .child(div().h(px(24.)).flex_none().px_2().flex().items_center().bg(t.panel()).border_t_1().border_color(t.line()).text_color(t.dim()).child(self.status()))
            .children(panel)
            .children(menu)
    }
}
