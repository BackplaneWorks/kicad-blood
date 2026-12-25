//! The pin or pad table under the drawing: sorted by any column, one row for all pins of a name,
//! the pins of one unit alone, and pins from and to other programs as CSV.
use super::*;
use crate::editors::pin_table::{self, Look, Picked};

/// Lines go up to this, however long the table.
const LINE: f32 = 24.;
const UNIT: f32 = 70.;

type State = (u64, usize, Look, Picked);

#[derive(Default)]
pub(super) struct Table {
    look: Look,
    picked: Picked,
    /// The row a shift-click counts from.
    from: Option<u64>,
    /// Where the menu that reads pins was opened, for the question that may follow.
    asked: Point<Pixels>,
    /// What `rows` was made of.
    of: Option<State>,
    rows: Rc<Vec<Vec<u64>>>,
    numbers: SharedString,
    twice: SharedString,
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Clipboard,
    File,
}

impl LibraryEditor {
    /// Bring the rows up to date. They hold until the symbol or the way it is looked at changes.
    pub(super) fn lay_table(&mut self) {
        let same = |t: &Table| t.of.as_ref().is_some_and(|o| (o.0, o.1, o.2) == (self.doc.state, self.current, t.look) && o.3 == t.picked);
        if same(&self.table) {
            return;
        }
        let Some(cell) = self.doc.cell(self.current) else { return };
        self.table.picked.check(&*self.kind, cell);
        let of = (self.doc.state, self.current, self.table.look, self.table.picked.clone());
        self.table.rows = Rc::new(pin_table::rows(&*self.kind, cell, &self.table.look, &self.table.picked));
        let (numbers, twice) = pin_table::summary(&*self.kind, cell);
        // Pads that are connected inside share a number by design.
        let twice = if self.doc.symbols && !cell.flag("duplicate_pin_numbers_are_jumpers") { twice.join(", ") } else { String::new() };
        (self.table.numbers, self.table.twice) = (numbers.into(), twice.into());
        self.table.of = Some(of);
    }

    pub(super) fn row_fields(&self, pins: &[u64]) -> Vec<Field> {
        let mut out = self.fields_of(&pins.iter().copied().collect());
        if let Some(cell) = self.cell().filter(|_| pins.len() > 1) {
            out.insert(0, pin_table::numbers_field(cell, pins));
        }
        out
    }

    pub(super) fn set_row(&mut self, pins: Vec<u64>, f: &Field, value: &str, cx: &mut Context<Self>) {
        if f.label != "Number" || pins.len() < 2 {
            return self.set(&pins.into_iter().collect(), f, value, cx);
        }
        if let Some(made) = self.edit(cx, |cell| pin_table::renumber(cell, &pins, value)) {
            self.pick(made, cx);
        }
    }

    fn pick(&mut self, pins: BTreeSet<u64>, cx: &mut Context<Self>) {
        self.selected = pins;
        self.set_panel_unit();
        self.refresh(cx);
    }

    fn look(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Look)) {
        self.commit_field(cx);
        f(&mut self.table.look);
        self.table.from = None;
        cx.notify();
    }

    /// A click on a row: ctrl adds it or takes it away, shift takes all up to it.
    fn pick_row(&mut self, i: usize, how: gpui::Modifiers, cx: &mut Context<Self>) {
        self.commit_field(cx);
        let rows = self.table.rows.clone();
        let Some(row) = rows.get(i) else { return };
        let on = row.iter().all(|p| self.selected.contains(p));
        if how.shift {
            let from = self.table.from.and_then(|p| rows.iter().position(|r| r.contains(&p))).unwrap_or(i);
            let all = rows[from.min(i)..=from.max(i)].iter().flatten().copied().collect();
            return self.pick(all, cx);
        }
        self.table.from = row.first().copied();
        if how.secondary() {
            let mut all = self.selected.clone();
            row.iter().for_each(|p| if on { all.remove(p); } else { all.insert(*p); });
            return self.pick(all, cx);
        }
        self.go_to(row[0], cx);
        if row.len() > 1 {
            self.pick(row.iter().copied().collect(), cx);
        }
    }

    fn choose(&mut self, at: Point<Pixels>, options: Vec<String>, current: Option<usize>, pick: impl Fn(&mut Self, usize, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        self.commit_field(cx);
        self.menu = Some(Menu { at, options: options.into_iter().map(|o| (o.into(), None)).collect(), current, pick: Rc::new(pick) });
        cx.notify();
    }

    fn unit_names(&self) -> Vec<String> {
        let cell = self.cell();
        (0..=self.units()).map(|u| cell.map(|c| pin_table::unit_label(c, u)).unwrap_or_default()).collect()
    }
    fn style_names(&self) -> Vec<String> {
        let cell = self.cell();
        (0..=self.styles()).map(|s| cell.map(|c| pin_table::style_label(c, s)).unwrap_or_default()).collect()
    }

    fn move_pins(&mut self, pins: &[u64], number: Option<u32>, style: Option<u32>, cx: &mut Context<Self>) {
        if let Some(made) = self.edit(cx, |cell| pin_table::change_unit(cell, pins, number, style)) {
            self.pick(made, cx);
        }
    }

    fn add_pin(&mut self, cx: &mut Context<Self>) {
        self.commit_field(cx);
        let unit = self.unit;
        if let Some(at) = self.edit(cx, |cell| pin_table::append(cell, unit)) {
            self.go_to(at, cx);
            self.begin(Target::Row(vec![at]), "Number");
        }
    }

    /// The table as CSV, of the rows on show or of every pin in the order of the file.
    fn table_csv(&self, shown: bool) -> Option<(usize, String)> {
        let cell = self.cell()?;
        let pins: Vec<u64> = if shown { self.table.rows.iter().flatten().copied().collect() } else { self.kind.rows(cell).into_iter().map(|r| r.0).collect() };
        Some((pins.len(), pin_table::to_csv(cell, &pins, self.units(), self.styles())))
    }

    fn export_table(&mut self, shown: bool, way: Way, cx: &mut Context<Self>) {
        let Some((count, text)) = self.table_csv(shown) else { return };
        if way == Way::Clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.message = Some(format!("{count} pins copied as CSV"));
            return cx.notify();
        }
        let name: String = self.cell().map(|c| c.arg(0)).unwrap_or_default().chars().map(|c| if "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
        let prompt = cx.prompt_for_new_path(self.doc.path.parent().unwrap_or(Path::new(".")), Some(&format!("{name}.csv")));
        cx.spawn(async move |this, cx| {
            let note = match prompt.await {
                Ok(Ok(None)) => return,
                Ok(Ok(Some(path))) => {
                    let to = path.display().to_string();
                    match cx.background_executor().spawn(async move { std::fs::write(&path, text) }).await {
                        Ok(()) => format!("{count} pins saved to {to}"),
                        Err(e) => format!("{to}: {e}"),
                    }
                }
                Ok(Err(e)) => e.to_string(),
                Err(e) => e.to_string(),
            };
            let _ = this.update(cx, |this, cx| {
                this.message = Some(note);
                cx.notify();
            });
        }).detach();
    }

    fn import_table(&mut self, replace: bool, way: Way, cx: &mut Context<Self>) {
        if way == Way::Clipboard {
            let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
            return self.read_table(&text, replace, cx);
        }
        let current = self.current;
        let prompt = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Read pins".into()) });
        cx.spawn(async move |this, cx| {
            let read = match prompt.await {
                Ok(Ok(None)) => return,
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => cx.background_executor().spawn(async move { std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display())) }).await,
                    None => return,
                },
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = this.update(cx, |this, cx| match read {
                // Another symbol was opened meanwhile.
                Ok(_) if this.current != current => {}
                Ok(text) => this.read_table(&text, replace, cx),
                Err(e) => {
                    this.message = Some(e);
                    cx.notify();
                }
            });
        }).detach();
    }

    fn read_table(&mut self, text: &str, replace: bool, cx: &mut Context<Self>) {
        if pin_table::needs_unit(text) {
            let text = text.to_owned();
            let options = ["The table's numbers are in mm", "The table's numbers are in mils", "The table's numbers are in inches"];
            return self.choose(self.table.asked, options.map(String::from).to_vec(), None, move |this, i, cx| this.put_table(&text, replace, [1., 0.0254, 25.4][i], cx), cx);
        }
        self.put_table(text, replace, 1., cx);
    }

    fn put_table(&mut self, text: &str, replace: bool, bare: f64, cx: &mut Context<Self>) {
        if let Some((made, note)) = self.edit(cx, |cell| pin_table::from_csv(cell, text, replace, bare)) {
            self.table.look.grouped = false;
            self.pick(made, cx);
            self.message = note;
        }
    }

    fn table_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = &self.theme;
        let look = self.table.look;
        let button = |id: &'static str, image: Icon, label: String, tip: &'static str, on: bool, more: bool| {
            div().id(id).h(px(22.)).px_2().flex().flex_none().items_center().gap_1().cursor_pointer()
                .when(on, |d| d.bg(t.active()))
                .hover(|s| s.bg(t.hover()))
                // A menu opens where the tip would be.
                .when(!more, |d| d.tooltip(tooltip(tip, "", t)))
                .child(icon(image).size(px(14.)).text_color(t.accent()))
                .child(label)
                .when(more, |d| d.child(icon(Icon::ChevronDown).size(px(12.)).text_color(t.dim())))
        };
        let what = if self.doc.symbols { "pins" } else { "pads" };
        let shown: usize = self.table.rows.iter().map(Vec::len).sum();
        let all = self.cell().map_or(0, |c| self.kind.rows(c).len());
        let count = if shown == all { format!("{all} {what}") } else { format!("{shown} of {all} {what}") };
        let mut bar = div().h(px(26.)).px_1().flex().flex_none().items_center().gap_1().border_b_1().border_color(t.line());
        if self.doc.symbols {
            bar = bar.child(button("group", Icon::Group, "Group by name".into(), "One row for all pins of a name", look.grouped, false)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.table.picked.together = None;
                    this.look(cx, |l| l.grouped = !l.grouped);
                })));
            // As many rows as are wholly selected.
            let picked = self.table.rows.iter().filter(|r| r.iter().all(|p| self.selected.contains(p))).count();
            let together = self.table.picked.together.is_some();
            if together || picked > 1 {
                bar = bar.child(button("group-picked", Icon::Group, "Group selected".into(), "One row for the selected pins, to edit them as one", together, false).on_click(cx.listener(|this, _, _, cx| {
                    let on = this.table.picked.together.is_none();
                    this.table.picked.together = on.then(|| this.selected.clone());
                    this.look(cx, |l| l.grouped = false);
                })));
            }
            let only = self.table.picked.only.is_some();
            if only || !self.selected.is_empty() {
                bar = bar.child(button("only-picked", Icon::Filter, "Only selected".into(), "Show the pins that are selected now", only, false).on_click(cx.listener(|this, _, _, cx| {
                    let on = this.table.picked.only.is_none();
                    this.table.picked.only = on.then(|| this.selected.clone());
                    this.look(cx, |_| {});
                })));
            }
            for (style, names, now) in [(false, self.unit_names(), look.unit), (true, self.style_names(), look.style)] {
                if names.len() < 3 {
                    continue;
                }
                let own = now.and_then(|u| names.get(u as usize).cloned());
                let (id, tip) = if style { ("only-style", "Show the pins of one body style") } else { ("only-unit", "Show the pins of one unit") };
                let label = own.unwrap_or_else(|| if style { "All bodies" } else { "All units" }.into());
                bar = bar.child(button(id, Icon::Filter, label, tip, now.is_some(), true).on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                    let pick = move |this: &mut Self, i: usize, cx: &mut Context<Self>| {
                        let only = (i > 0).then_some(i as u32);
                        this.look(cx, |l| if style { l.style = only } else { l.unit = only });
                    };
                    this.choose(e.position(), names.clone(), Some(now.unwrap_or(0) as usize), pick, cx);
                })));
            }
            let own = self.cell().is_some_and(|c| c.get("extends").is_none());
            if own {
                bar = bar.child(button("add-pin", Icon::Plus, "Add pin".into(), "One more pin like the last", false, false).on_click(cx.listener(|this, _, window, cx| {
                    this.focus.focus(window);
                    this.add_pin(cx);
                })));
                bar = bar.child(button("read-pins", Icon::Import, "Import".into(), "Read pins from a table", false, true).on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                    this.table.asked = e.position();
                    let options = ["Add pins from the clipboard", "Add pins from a CSV file", "Replace all pins from the clipboard", "Replace all pins from a CSV file"];
                    this.choose(e.position(), options.map(String::from).to_vec(), None, |this, i, cx| this.import_table(i > 1, if i % 2 == 0 { Way::Clipboard } else { Way::File }, cx), cx);
                })));
            }
            bar = bar.child(button("write-pins", Icon::Export, "Export".into(), "Write the pins as a table", false, true).on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                let options = ["Copy all pins as CSV", "Save all pins as a CSV file", "Copy the pins on show as CSV", "Save the pins on show as a CSV file"];
                this.choose(e.position(), options.map(String::from).to_vec(), None, |this, i, cx| this.export_table(i > 1, if i % 2 == 0 { Way::Clipboard } else { Way::File }, cx), cx);
            })));
        }
        let (numbers, twice) = (self.table.numbers.clone(), self.table.twice.clone());
        let tell = |d: gpui::Div, text: &SharedString| d.min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text.clone());
        bar.child(div().flex_1())
            .when(!twice.is_empty(), |d| d.child(tell(div().max_w(px(180.)).text_color(t.danger()), &format!("Used twice: {twice}").into())))
            .child(tell(div().max_w(px(260.)).text_color(t.dim()), &numbers))
            .child(div().flex_none().px_1().child(count))
    }

    pub(super) fn render_table(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        if self.cell().is_none() {
            return div().into_any_element();
        }
        let bar = self.table_bar(cx);
        let rows = self.table.rows.clone();
        let (units, styles) = (self.unit_names(), self.style_names());
        let mut columns = self.kind.columns().to_vec();
        for (label, names) in [("Body", &styles), ("Unit", &units)] {
            if names.len() > 2 {
                columns.insert(2, (label, UNIT));
            }
        }
        if self.table.look.grouped || self.table.picked.together.is_some() {
            columns.insert(0, ("Count", 44.));
        }
        // The names between the edges, with the gaps.
        let wide = columns.iter().map(|c| c.1 + 8.).sum::<f32>() + 16.;
        let look = self.table.look;
        let head = columns.iter().map(|&(label, width)| {
            let on = look.by == label;
            div().id(label).w(px(width)).flex_none().flex().items_center().gap_1()
                .text_color(if on { t.text() } else { t.dim() })
                .child(label)
                .when(on, |d| d.child(icon(if look.down { Icon::ChevronDown } else { Icon::ChevronUp }).size(px(10.))))
                .when(label != "Count", |d| d.cursor_pointer().hover(|s| s.text_color(t.text())).on_click(cx.listener(move |this, _, _, cx| {
                    this.look(cx, |l| (l.by, l.down) = (label, l.by == label && !l.down));
                })))
        }).collect::<Vec<_>>();
        let list = uniform_list("table", rows.len(), cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            range.map(|i| this.table_row(i, &rows[i], &columns, &units, &styles, cx)).collect::<Vec<_>>()
        }));
        div().size_full().flex().flex_col().child(bar).child(
            div().id("table-wide").flex_1().min_h_0().overflow_x_scroll().child(
                div().min_w(px(wide)).h_full().flex().flex_col()
                    .child(div().h(px(LINE)).px_2().flex().flex_none().items_center().gap_2().bg(t.raise()).children(head))
                    .child(list.flex_1()),
            ),
        ).into_any_element()
    }

    fn table_row(&self, i: usize, row: &[u64], columns: &[(&'static str, f32)], units: &[String], styles: &[String], cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let t = self.theme;
        let target = Target::Row(row.to_vec());
        let fields = self.row_fields(row);
        let on = row.iter().all(|p| self.selected.contains(p));
        let places: Vec<Unit> = self.cell().map(|c| row.iter().map(|p| pin_table::place(c, *p)).collect()).unwrap_or_default();
        let mut line = div().id(i).h(px(LINE)).w_full().px_2().flex().items_center().gap_2().cursor_pointer()
            .when(on, |d| d.bg(t.active()))
            .hover(|s| s.bg(t.hover()))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                this.focus.focus(window);
                this.pick_row(i, e.modifiers(), cx);
            }));
        for (c, &(label, width)) in columns.iter().enumerate() {
            let slot = div().id(c).w(px(width)).flex_none().flex();
            let names = match label { "Unit" => Some((units, false)), "Body" => Some((styles, true)), _ => None };
            line = line.child(if let Some((names, style)) = names {
                let own = |u: &Unit| if style { u.style } else { u.number };
                let first = places.first().map(own).unwrap_or(0);
                let one = places.iter().all(|p| own(p) == first);
                let shown = if one { names.get(first as usize).cloned().unwrap_or_default() } else { MIXED.into() };
                let (pins, names) = (row.to_vec(), names.to_vec());
                slot.whitespace_nowrap().overflow_hidden().when(!one, |d| d.text_color(t.faint())).child(shown).on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                    if !on || e.modifiers().modified() {
                        return;
                    }
                    let pins = pins.clone();
                    let pick = move |this: &mut Self, k: usize, cx: &mut Context<Self>| {
                        let k = Some(k as u32);
                        if style { this.move_pins(&pins, None, k, cx) } else { this.move_pins(&pins, k, None, cx) }
                    };
                    this.choose(e.position(), names.clone(), one.then_some(first as usize), pick, cx);
                    cx.stop_propagation();
                }))
            } else if label == "Count" {
                slot.text_color(t.dim()).child(row.len().to_string())
            } else if let Some(f) = fields.iter().find(|f| f.label == label).cloned() {
                let target = target.clone();
                slot.child(self.render_value(&target, &f)).on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    // The first click selects the row, the next one edits.
                    if on && !e.modifiers().modified() {
                        this.activate(target.clone(), &f, e.position(), window, cx);
                        cx.stop_propagation();
                    }
                }))
            } else {
                slot
            });
        }
        line
    }
}
