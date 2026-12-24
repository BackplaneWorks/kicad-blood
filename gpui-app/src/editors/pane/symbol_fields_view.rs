//! How the Symbol Fields Table looks.
use super::*;
use super::manager::Command as Variant;
use super::formats::{Command as Fmt, Field};
use super::presets::Command as View;
use ui::{Icon, icon, tooltip};

/// How much of the width a column asks for beside the others.
fn share(c: &Column) -> f32 {
    match c.name.as_str() {
        QUANTITY | NUMBER => 0.35,
        name if mark_of(name).is_some() => 0.7,
        REFERENCE | "Footprint" | "Description" => 1.8,
        _ => 1.2,
    }
}

/// A heading that fits its narrow column. The whole name is in the list beside the table and the tip.
fn heading(c: &Column) -> String {
    let marked = mark_of(&c.name).filter(|m| c.label == m.label);
    marked.and_then(|m| m.label.strip_prefix("Exclude from ")).map_or_else(|| c.label.clone(), |rest| {
        let short = match rest { "Simulation" => "sim", "Position Files" => "position", "Board" => "board", _ => rest };
        format!("Not in {short}")
    })
}

/// The text with its caret, or all of it lit when it is selected.
fn typed(text: &TextBox, t: &Theme) -> Div {
    let whole = !text.selected().is_empty();
    let content = if whole { text.text.clone() } else {
        let (a, b) = text.text.split_at(text.caret);
        format!("{a}│{b}")
    };
    div().w_full().overflow_hidden().whitespace_nowrap().text_color(t.text()).when(whole, |d| d.bg(t.active())).child(SharedString::from(content))
}

pub(in crate::editors::pane) fn render(table: &Table, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let t = *t;
    let click = |action| cx.listener(move |this, _: &MouseDownEvent, _, cx| this.fields_action(action, cx));
    let box_ = |id: &'static str, glyph: Icon, w: f32, action: Action, active: Option<&TextBox>, empty: String, lit: bool| {
        div()
            .id(id)
            .w(px(w))
            .h(px(24.))
            .px_2()
            .gap_1()
            .flex()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(t.bg())
            .border_1()
            .border_color(if active.is_some() { t.accent() } else { t.line() })
            .cursor_text()
            .on_mouse_down(MouseButton::Left, click(action))
            .child(icon(glyph).size(px(12.)).text_color(if lit { t.accent() } else { t.dim() }))
            .child(match active {
                Some(text) => typed(text, &t),
                None => div().text_color(if lit { t.text() } else { t.faint() }).child(SharedString::from(empty)),
            })
    };
    let button = |id: &'static str, glyph: Icon, label: &str, action: Action, primary: bool, able: bool| {
        let fg = if !able { t.faint() } else if primary { t.on_accent() } else { t.text() };
        div()
            .id(id)
            .h(px(24.))
            .px_2()
            .gap_1()
            .flex()
            .flex_shrink_0()
            .items_center()
            .whitespace_nowrap()
            .bg(if primary && able { t.accent() } else { t.raise() })
            .text_color(fg)
            .when(able, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, click(action)))
            .child(icon(glyph).size(px(13.)).text_color(fg))
            .child(label.to_owned())
    };
    if let Some(p) = &table.preview {
        return div().absolute().inset_0().p(px(28.)).flex().occlude().bg(t.overlay_backdrop())
            .child(div().size_full().flex().flex_col().bg(t.panel()).text_color(t.text()).text_size(px(12.))
                .child(div().flex().flex_wrap().items_center().gap_2().p_2()
                    .child(button("return-table", Icon::Table, "Back to fields", Action::Preview, true, true)
                        .tooltip(tooltip("Return to fields", Some("Esc"), t)))
                    .child(button("fit-variant", Icon::ZoomFit, "Sheet", Action::FitPreview(false), false, true)
                        .tooltip(tooltip("Fit sheet", Some("Home"), t)))
                    .child(button("fit-overrides", Icon::ZoomSelection, "Changes", Action::FitPreview(true), false, p.changes.is_some())
                        .tooltip(tooltip("Fit changed parts", None, t)))
                    .child(div().flex_1().overflow_hidden().child(p.title.clone())))
                .child(div().id("variant-sheet").flex_1().min_h_0()
                    .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                        if let Some(p) = this.fields.as_mut().and_then(|table| table.preview.as_mut()) {
                            let dy = f32::from(e.delta.pixel_delta(px(40.)).y);
                            p.view.zoom(e.position, (dy as f64 * 0.005).exp());
                            cx.notify();
                        }
                        cx.stop_propagation();
                    }))
                    .child(canvas::render_themed(&p.view, &p.scene, &t))));
    }
    let ticked = move |on: bool, color| {
        div().w(px(13.)).h(px(13.)).flex_shrink_0().flex().items_center().justify_center().border_1().border_color(if on { color } else { t.dim() })
            .when(on, move |d| d.bg(color).child(icon(Icon::Check).size(px(10.)).text_color(t.on_accent())))
    };
    let tick = move |on: bool| ticked(on, t.accent());
    let now = |what: Typing| table.typing.as_ref().filter(|(w, _)| *w == what).map(|(_, text)| text);

    let mut names = div().id("fields-columns").flex_1().min_h_0().overflow_y_scroll();
    for (i, c) in table.columns.iter().enumerate() {
        let renames = table.renames(i);
        names = names.child(
            div()
                .id(("fields-column", i))
                .h(px(24.))
                .px_2()
                .gap_2()
                .flex()
                .items_center()
                .hover(move |s| s.bg(t.hover()))
                .child(div().id(("fields-show", i)).cursor_pointer().tooltip(tooltip("Show this column", None, t)).on_mouse_down(MouseButton::Left, click(Action::Show(i))).child(tick(c.show)))
                .child(
                    div()
                        .id(("fields-group", i))
                        .p(px(2.))
                        .when(c.group, |d| d.bg(t.active()))
                        .cursor_pointer()
                        .tooltip(tooltip("Put parts together that are alike in this", None, t))
                        .on_mouse_down(MouseButton::Left, click(Action::Group(i)))
                        .child(icon(Icon::Group).size(px(13.)).text_color(if c.group { t.accent() } else { t.faint() })),
                )
                .child(match now(Typing::Rename(i)) {
                    Some(text) => typed(text, &t).into_any_element(),
                    None => div()
                        .id(("fields-name", i))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(if c.was.is_some() { t.warn() } else if c.show { t.text() } else { t.dim() })
                        .when(renames, |d| d.cursor_text().tooltip(tooltip("Rename this field on all parts", None, t)).on_mouse_down(MouseButton::Left, click(Action::Rename(i))))
                        .child(SharedString::from(c.label.clone()))
                        .into_any_element(),
                }),
        );
    }

    let shown: Vec<usize> = table.shown().collect();
    let whole: f32 = shown.iter().map(|&c| share(&table.columns[c])).sum();
    let cell = move |part: f32| div().w(relative(part / whole)).h_full().px_1p5().flex().items_center().gap_1().overflow_hidden().whitespace_nowrap().border_r_1().border_color(t.line());
    let mut head = div().h(px(25.)).flex_shrink_0().w_full().flex().bg(t.raise()).border_b_1().border_color(t.line());
    for &c in &shown {
        let sorted = table.sort.0 == c;
        head = head.child(
            cell(share(&table.columns[c]))
                .id(("fields-head", c))
                .cursor_pointer()
                .text_color(if sorted { t.accent() } else { t.dim() })
                .hover(move |s| s.text_color(t.text()))
                .on_mouse_down(MouseButton::Left, click(Action::Sort(c)))
                .tooltip(tooltip(table.columns[c].label.clone(), None, t))
                .child(div().min_w_0().truncate().child(SharedString::from(heading(&table.columns[c]))))
                .when(sorted, |d| d.child(icon(if table.sort.1 { Icon::ChevronDown } else { Icon::ChevronUp }).size(px(10.)).text_color(t.accent()))),
        );
    }
    let list = uniform_list(
        "fields-rows",
        table.rows.len(),
        cx.processor(move |this: &mut KicadBloodPane, range: std::ops::Range<usize>, _, cx| {
            let Some(table) = this.fields.as_ref() else { return vec![] };
            let shown: Vec<usize> = table.shown().collect();
            range.filter(|&i| i < table.rows.len()).map(|i| {
                let row = &table.rows[i];
                let many = !row.inner && row.parts.len() > 1;
                let line = div().id(i).w_full().h(px(23.)).flex().border_b_1().border_color(t.line()).bg(if row.inner { t.bg() } else { t.panel() }).hover(move |s| s.bg(t.hover()));
                line.children(shown.iter().map(|&c| {
                    let column = &table.columns[c];
                    let here = table.at == (i, c);
                    let writing = table.typing.as_ref().filter(|(w, _)| here && *w == Typing::Cell).map(|(_, text)| text);
                    let (text, mixed) = table.cell(i, c);
                    let marks = mark_of(&column.name).is_some();
                    let color = if mixed { t.faint() } else if table.is_changed(i, c) { t.warn() } else if column.name == REFERENCE { t.text() } else { t.dim() };
                    let reference = column.name == REFERENCE;
                    let mut d = cell(share(column))
                        .id(("fields-cell", c))
                        .when(here, |d| d.bg(t.active()).border_1().border_color(t.accent()))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.fields_action(Action::Cell(i, c, e.click_count), cx)));
                    if reference && many {
                        let open = table.rows.get(i + 1).is_some_and(|r| r.inner);
                        d = d.child(
                            div()
                                .id(("fields-open", i))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.fields_action(Action::Open(i), cx)
                                }))
                                .child(icon(if open { Icon::ChevronDown } else { Icon::ChevronRight }).size(px(11.)).text_color(t.dim())),
                        );
                    } else if reference {
                        d = d.pl(px(if row.inner { 28. } else { 21. }));
                    }
                    if marks && row.parts.iter().all(|&p| table.parts[p].inherited.value(&column.name).is_some()) {
                        return d.tooltip(tooltip("Set by a parent sheet or rule area", None, t))
                            .child(ticked(true, t.dim()))
                            .child(icon(Icon::Lock).size(px(10.)).text_color(t.dim()));
                    }
                    match writing {
                        Some(text) => d.child(typed(text, &t)),
                        None if marks => d.child(match (mixed, text.is_empty()) {
                            (true, _) => div().w(px(13.)).h(px(13.)).flex().items_center().justify_center().border_1().border_color(t.dim()).child(icon(Icon::Minus).size(px(10.)).text_color(color)),
                            // One that was taken away has nothing to colour but its frame.
                            (_, true) if color == t.warn() => ticked(false, color).border_color(color),
                            (_, off) => ticked(!off, if color == t.warn() { color } else { t.accent() }),
                        }),
                        None => {
                            let whole = SharedString::from(text.clone());
                            d.when(text.len() > 12, |d| d.tooltip(tooltip(whole, None, t)))
                                .child(div().min_w_0().truncate().text_color(color).child(SharedString::from(if mixed { format!("different: {text}") } else { text })))
                        }
                    }
                }))
            }).collect()
        }),
    )
    .track_scroll(table.scroll.clone());

    let groups = table.rows.iter().filter(|r| !r.inner).count();
    let parts: usize = table.rows.iter().filter(|r| !r.inner).map(|r| r.parts.len()).sum();
    let count = match (parts, groups) {
        (1, _) => "1 part".to_owned(),
        (_, 1) => format!("{parts} parts in 1 row"),
        _ if parts == groups => format!("{parts} parts"),
        _ => format!("{parts} parts in {groups} rows"),
    };
    let pending = table.pending();
    let switch = |id: &'static str, label: &'static str, on: bool, action| {
        div().id(id).flex().flex_shrink_0().items_center().gap_1().whitespace_nowrap().cursor_pointer().text_color(t.dim()).on_mouse_down(MouseButton::Left, click(action)).child(tick(on)).child(label)
    };
    let (note, color) = if !table.error.is_empty() { (table.error.clone(), t.warn()) } else if pending > 0 {
        (format!("{pending} symbol{} to write", if pending == 1 { "" } else { "s" }), t.warn())
    } else { (table.note.clone(), t.dim()) };
    div()
        .absolute()
        .inset_0()
        .p(px(28.))
        .flex()
        .occlude()
        .bg(t.overlay_backdrop())
        .child(
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(t.panel())
                .border_1()
                .border_color(t.rule())
                .text_size(px(11.))
                .child(
                    div()
                        .flex().flex_wrap()
                        .flex_shrink_0()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .bg(t.raise())
                        .border_b_1()
                        .border_color(t.line())
                        .child(icon(Icon::Table).size(px(15.)).text_color(t.accent()))
                        .child(div().text_size(px(12.)).whitespace_nowrap().text_color(t.text()).child("Symbol Fields Table"))
                        .child(box_("fields-filter", Icon::Filter, 220., Action::Filter, now(Typing::Filter),
                            if table.filter.is_empty() { "Filter".into() } else { table.filter.clone() }, !table.filter.is_empty()))
                        .child(switch("fields-grouped", "Group", table.grouped, Action::Grouped))
                        .child(switch("fields-listed", "Only what is in the BOM", table.listed, Action::Listed))
                        .child(div().flex_1().min_w_0().truncate().text_color(t.dim()).child(SharedString::from(count)))
                        .child(
                            div()
                                .id("fields-close")
                                .p(px(3.))
                                .cursor_pointer()
                                .hover(move |s| s.bg(t.hover()))
                                .tooltip(tooltip("Close", Some("Esc"), t))
                                .on_mouse_down(MouseButton::Left, click(Action::Close))
                                .child(icon(Icon::Close).size(px(13.)).text_color(t.dim())),
                        ),
                )
                .child(
                    div().flex().flex_wrap().flex_shrink_0().items_center().gap_2().px_3().py_1()
                        .border_b_1().border_color(t.line())
                        .child(button("view-prev", Icon::ChevronLeft, "", Action::View(View::Previous), false, table.views.multiple())
                            .tooltip(tooltip("Previous preset", None, t)))
                        .child(box_("view-name", Icon::Table, 168., Action::View(View::Name), now(Typing::Preset),
                            if table.views.name.is_empty() { "Project view".into() } else { table.views.name.clone() }, !table.views.name.is_empty())
                            .tooltip(tooltip("Type a new preset name or clear to save only the project view", None, t)))
                        .child(button("view-next", Icon::ChevronRight, "", Action::View(View::Next), false, table.views.multiple())
                            .tooltip(tooltip("Next preset", None, t)))
                        .child(button("view-save", Icon::Save, "Save view", Action::View(View::Save), false, table.views.can_save())
                            .tooltip(tooltip("Save the current view to this project without applying symbol edits", None, t)))
                        .child(button("view-delete", Icon::Delete, if table.views.deleting { "Confirm delete" } else { "Delete preset" },
                            Action::View(View::Delete), false, table.views.named()))
                        .child(button("view-scope", Icon::Filter, table.views.scope.label(), Action::View(View::Scope), false, true)
                            .tooltip(tooltip("Change which fields the filter searches", None, t)))
                        .when(!table.variants.is_empty(), |d| d.child(
                            button("fields-variant", Icon::Layers, if table.variant.is_empty() { "Base design" } else { &table.variant },
                                Action::NextVariant, false, true)
                                .w(px(154.)).overflow_hidden()
                                .tooltip(tooltip("Next assembly variant. Edits affect only the displayed variant.", None, t))))
                        .when(!table.variants.is_empty(), |d| d.child(
                            button("preview-variant", Icon::Eye, "Preview", Action::Preview, false, true)
                                .tooltip(tooltip("Preview the active schematic sheet with these assembly options", None, t))))
                        .child(button("variant-manager", Icon::Settings, "Variants", Action::Manage(Variant::Toggle), table.manager.open, true)
                            .tooltip(tooltip("Create and manage assembly variants", None, t)))
                        .child(switch("view-dnp", "Hide DNP", table.views.exclude_dnp, Action::View(View::Dnp))),
                )
                .when(table.manager.open, |d| {
                    let e = &table.manager;
                    d.child(div().flex().flex_wrap().flex_shrink_0().items_center().gap_2().px_3().py_1()
                        .border_b_1().border_color(t.line())
                        .child(button("variant-new", Icon::New, "New", Action::Manage(Variant::New), false, true))
                        .child(box_("variant-name", Icon::Layers, 164., Action::Manage(Variant::Name), now(Typing::VariantName),
                            if e.name.is_empty() { "Variant name".into() } else { e.name.clone() }, !e.name.is_empty()))
                        .child(box_("variant-desc", Icon::Text, 220., Action::Manage(Variant::Description), now(Typing::VariantDescription),
                            if e.description.is_empty() { "Description".into() } else { e.description.clone() }, !e.description.is_empty()))
                        .child(button("variant-save", Icon::Save, if e.new { "Create" } else { "Save variant" }, Action::Manage(Variant::Save), false, table.views.can_save())
                            .tooltip(tooltip("Writes the project now. Save changed sheets with Ctrl+S.", None, t)))
                        .child(button("variant-delete", Icon::Delete, if e.confirm { "Confirm delete" } else { "Delete variant" },
                            Action::Manage(Variant::Delete), false, !e.new && table.views.can_save())))
                })
                .when(table.formats.open, |d| {
                    let field = |id, label: &'static str, field, width| {
                        div().flex().items_center().gap_1().text_color(t.dim()).child(label)
                            .child(box_(id, Icon::Table, width, Action::Format(Fmt::Edit(field)), now(Typing::Format(field)),
                                table.formats.text(field), true)
                                .tooltip(tooltip(if field == Field::Name { "Use a new name to save a copy" } else { r"Enter a separator or leave blank. Use \t for tab." }, None, t)))
                    };
                    let (tabs, lines, mark) = table.formats.flags();
                    d.child(div().flex().flex_wrap().flex_shrink_0().items_center().gap_2().px_3().py_1()
                        .border_b_1().border_color(t.line())
                        .child(field("fmt-name", "Format", Field::Name, 145.))
                        .child(field("fmt-columns", "Columns", Field::Columns, 66.))
                        .child(field("fmt-quotes", "Quotes", Field::Quotes, 62.))
                        .child(field("fmt-refs", "Refs", Field::References, 66.))
                        .child(field("fmt-range", "Range", Field::Range, 62.))
                        .child(switch("fmt-tabs", "Keep tabs", tabs, Action::Format(Fmt::Tabs)))
                        .child(switch("fmt-lines", "Keep line breaks", lines, Action::Format(Fmt::Lines)))
                        .child(switch("fmt-mark", "UTF-8 BOM", mark, Action::Format(Fmt::Mark)))
                        .child(button("fmt-save", Icon::Save, "Save format", Action::Format(Fmt::Save), false, table.views.can_save())
                            .tooltip(tooltip("Save or update this named format and make it the project default", None, t)))
                        .child(button("fmt-delete", Icon::Delete, if table.formats.deleting { "Confirm delete" } else { "Delete format" },
                            Action::Format(Fmt::Delete), false, table.views.can_save())))
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(
                            div()
                                .w(px(200.))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .border_r_1()
                                .border_color(t.line())
                                .child(names)
                                .child(div().p_1p5().child(box_("fields-new", Icon::Plus, 186., Action::NewField, now(Typing::NewField), "New field".into(), false))),
                        )
                        .child(
                            div().flex_1().min_w_0().flex().flex_col().child(head)
                                .when(table.rows.is_empty(), |d| d.child(div().p_2().text_color(t.dim()).child("No parts match the current filters")))
                                .child(list.flex_1().min_h_0()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_1p5()
                        .bg(t.raise())
                        .border_t_1()
                        .border_color(t.line())
                        .child(div().flex_1().min_w_0().truncate().text_color(color).child(SharedString::from(note)))
                        .child(button("fmt-toggle", Icon::Settings, "", Action::Format(Fmt::Toggle), table.formats.open, true)
                            .tooltip(tooltip("Edit export format", None, t)))
                        .child(box_("fields-format", Icon::ChevronRight, 128., Action::NextFormat, None, table.formats.current().name.clone(), true)
                            .cursor_pointer().flex_shrink_0()
                            .tooltip(tooltip(table.formats.current().description(), None, t)))
                        .child(button("fields-export", Icon::Export, "Export", Action::Export, false, true))
                        .child(button("fields-undo", Icon::Undo, "Undo", Action::Undo, false, !table.past.is_empty()))
                        .child(button("fields-apply", Icon::Check, "Apply", Action::Apply, true, pending > 0)),
                ),
        )
}
