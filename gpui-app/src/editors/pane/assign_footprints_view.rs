//! How Assign Footprints looks.
use super::*;
use super::assign::{Assign, Command, Focus};
use ui::{Icon, icon, tooltip};

pub(in crate::editors::pane) fn render(a: &Assign, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let t = *t;
    let click = |command| cx.listener(move |this, _: &MouseDownEvent, _, cx| this.assign_command(command, cx));
    let button = |id: &'static str, glyph: Icon, label: &'static str, command: Command, primary: bool, able: bool| {
        let fg = if !able { t.faint() } else if primary { t.on_accent() } else { t.text() };
        div().id(id).h(px(24.)).px_2().gap_1().flex().flex_shrink_0().items_center().whitespace_nowrap()
            .bg(if primary && able { t.accent() } else { t.raise() })
            .text_color(fg)
            .when(able, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, click(command)))
            .child(icon(glyph).size(px(13.)).text_color(fg))
            .when(!label.is_empty(), |d| d.child(label))
    };
    let row_btn = |id: (&'static str, usize), glyph: Icon, command: Command, able: bool| {
        let fg = if !able { t.faint() } else { t.text() };
        div().id(id).h(px(18.)).px_1().flex().flex_shrink_0().items_center()
            .bg(t.raise()).text_color(fg)
            .when(able, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, click(command)))
            .child(icon(glyph).size(px(11.)).text_color(fg))
    };
    let switch = |id: &'static str, label: &'static str, tip: &'static str, on: bool, command| {
        div().id(id).flex().flex_shrink_0().items_center().gap_1().whitespace_nowrap().cursor_pointer().text_color(if on { t.text() } else { t.dim() })
            .on_mouse_down(MouseButton::Left, click(command))
            .tooltip(tooltip(tip, None, t))
            .child(div().w(px(13.)).h(px(13.)).flex_shrink_0().flex().items_center().justify_center().border_1().border_color(if on { t.accent() } else { t.dim() })
                .when(on, |d| d.bg(t.accent()).child(icon(Icon::Check).size(px(10.)).text_color(t.on_accent()))))
            .child(label)
    };
    let head = |label: String, on: bool| {
        div().h(px(25.)).flex_shrink_0().px_2().flex().items_center().overflow_hidden().whitespace_nowrap()
            .bg(t.raise()).border_b_1().border_color(if on { t.accent() } else { t.line() })
            .text_color(if on { t.accent() } else { t.dim() }).child(SharedString::from(label))
    };
    let row = move |i: usize, chosen: bool, focused: bool| {
        div().id(i).w_full().h(px(22.)).px_2().gap_2().flex().items_center().overflow_hidden().whitespace_nowrap()
            .when(chosen, |d| d.bg(t.active()))
            .border_l_2()
            .border_color(if focused { t.accent() } else { transparent_black().into() })
            .when(!chosen, |d| d.hover(move |s| s.bg(t.hover())))
    };
    let libraries = uniform_list("assign-libraries", a.libraries.len(), cx.processor(move |this: &mut KicadBloodPane, range: std::ops::Range<usize>, _, cx| {
        let Some(a) = this.assign.as_ref() else { return vec![] };
        range.filter(|&i| i < a.libraries.len()).map(|i| {
            let on = a.library == i;
            row(i, on && a.by_library, on && a.focus == Focus::Libraries)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| this.assign_command(Command::Library(i), cx)))
                .child(div().min_w_0().truncate().text_color(if a.by_library && on { t.text() } else { t.dim() }).child(SharedString::from(a.libraries[i].clone())))
        }).collect()
    })).track_scroll(a.scrolls[0].clone());
    let parts = uniform_list("assign-parts", a.items.len(), cx.processor(move |this: &mut KicadBloodPane, range: std::ops::Range<usize>, _, cx| {
        let Some(a) = this.assign.as_ref() else { return vec![] };
        range.filter(|&i| i < a.items.len()).map(|i| {
            let item = &a.items[i];
            let print = a.of(i).to_owned();
            let gone = !print.is_empty() && !a.known(&print);
            let color = if gone { t.danger() } else if a.changed(i) { t.warn() } else { t.text() };
            row(i, a.picked.contains(&i), a.at == i && a.focus == Focus::Parts)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    let m = &e.modifiers;
                    this.assign_command(Command::Part(i, m.control || m.platform, m.shift), cx)
                }))
                .child(div().w(px(64.)).flex_shrink_0().truncate().text_color(t.text()).child(SharedString::from(item.reference.clone())))
                .child(div().w(px(120.)).flex_shrink_0().truncate().text_color(t.dim()).child(SharedString::from(item.value.clone())))
                .child(match print.is_empty() {
                    true => div().text_color(if a.changed(i) { t.warn() } else { t.faint() }).child("No footprint"),
                    false => div().min_w_0().truncate().text_color(color).child(SharedString::from(print.clone())),
                })
                .when(gone, |d| d.tooltip(tooltip(format!("{print} is in none of the libraries"), None, t)))
        }).collect()
    })).track_scroll(a.scrolls[1].clone());
    let prints = uniform_list("assign-prints", a.shown.len(), cx.processor(move |this: &mut KicadBloodPane, range: std::ops::Range<usize>, _, cx| {
        let Some(a) = this.assign.as_ref() else { return vec![] };
        let Some(all) = a.prints.as_ref() else { return vec![] };
        let now = a.items.get(a.at).map(|_| a.of(a.at)).unwrap_or_default();
        range.filter_map(|i| Some((i, &all[*a.shown.get(i)?]))).map(|(i, p)| {
            row(i, a.print == i, a.print == i && a.focus == Focus::Prints)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.assign_command(Command::Print(i, e.click_count), cx)))
                .child(div().w(px(12.)).flex_shrink_0().when(p.id == now, |d| d.child(icon(Icon::Check).size(px(11.)).text_color(t.accent()))))
                .child(div().flex_1().min_w_0().truncate().text_color(t.text()).child(SharedString::from(p.id.clone())))
                .child(div().flex_shrink_0().text_color(t.faint()).child(SharedString::from(p.pads.to_string())))
        }).collect()
    })).track_scroll(a.scrolls[2].clone());

    let missing = a.missing();
    let pending = a.pending();
    let (note, color) = if !a.error.is_empty() { (a.error.clone(), t.warn()) } else if !a.note.is_empty() { (a.note.clone(), t.dim()) } else if pending > 0 {
        (format!("{pending} part{} to write", if pending == 1 { "" } else { "s" }), t.warn())
    } else { ("Double click or Enter assigns the footprint to the parts chosen".into(), t.dim()) };
    let suits = a.items.get(a.at).map(|item| {
        let filters = if item.filters.is_empty() { "no filters".to_owned() } else { item.filters.join(" ") };
        format!("{}: {} pins, {filters}", item.reference, item.pins)
    }).unwrap_or_default();
    let search = {
        let whole = !a.text.selected().is_empty();
        let (l, r) = a.text.text.split_at(a.text.caret);
        let empty = a.text.text.is_empty();
        div().id("assign-search").w(px(240.)).h(px(24.)).px_2().gap_1().flex().items_center().overflow_hidden().whitespace_nowrap()
            .bg(t.bg()).border_1().border_color(if empty { t.line() } else { t.accent() })
            .child(icon(Icon::Search).size(px(12.)).text_color(if empty { t.dim() } else { t.accent() }))
            .child(match (empty, whole) {
                (true, _) => div().text_color(t.faint()).child("Type to search footprints"),
                (_, true) => div().bg(t.active()).text_color(t.text()).child(SharedString::from(a.text.text.clone())),
                _ => div().text_color(t.text()).child(SharedString::from(format!("{l}│{r}"))),
            })
    };
    let chosen = a.chosen();
    let picture = div().h(relative(0.42)).flex_shrink_0().flex().flex_col().border_t_1().border_color(t.line())
        .child(div().id("assign-picture").flex_1().min_h_0()
            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                if let Some(a) = this.assign.as_mut() {
                    let dy = f32::from(e.delta.pixel_delta(px(40.)).y);
                    a.view.zoom(e.position, (dy as f64 * 0.005).exp());
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .when_some(a.drawn.as_ref(), |d, (_, scene)| d.child(canvas::render_themed(&a.view, scene, &t))))
        .child(div().px_2().py_1().flex_shrink_0().bg(t.raise()).text_color(t.dim()).truncate()
            .child(SharedString::from(chosen.map_or_else(|| "No footprint chosen".into(), |p| if p.says.is_empty() { p.id.clone() } else { p.says.clone() }))));
    let column = || div().h_full().min_w_0().flex().flex_col().border_r_1().border_color(t.line());
    let reading = a.prints.is_none();
    let equ_label = if a.equ_files.is_empty() {
        "Project .equ".to_string()
    } else {
        format!("Project .equ ({})", a.equ_files.len())
    };
    let equ_drawer = a.show_equ_list.then(|| {
        let mut list = div()
            .id("assign-equ-list")
            .max_h(px(110.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.));
        if a.equ_files.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_1()
                    .text_color(t.dim())
                    .child("No project .equ files configured. Add .equ files to use with Automatic."),
            );
        } else {
            let count = a.equ_files.len();
            for (i, entry) in a.equ_files.iter().enumerate() {
                list = list.child(
                    div()
                        .id(("assign-equ-row", i))
                        .h(px(22.))
                        .px_2()
                        .gap_2()
                        .flex()
                        .items_center()
                        .bg(t.bg())
                        .border_1()
                        .border_color(t.line())
                        .child(div().w(px(20.)).flex_shrink_0().text_color(t.faint()).child(SharedString::from(format!("{}.", i + 1))))
                        .child(div().flex_1().min_w_0().truncate().text_color(t.text()).child(SharedString::from(entry.clone())))
                        .child(row_btn(("assign-equ-up", i), Icon::ChevronUp, Command::MoveProjectEqu(i, -1), i > 0))
                        .child(row_btn(("assign-equ-down", i), Icon::ChevronDown, Command::MoveProjectEqu(i, 1), i + 1 < count))
                        .child(row_btn(("assign-equ-del", i), Icon::Close, Command::RemoveProjectEqu(i), true)),
                );
            }
        }
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_1p5()
            .bg(t.panel())
            .border_b_1()
            .border_color(t.line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(div().text_color(t.dim()).child("Project footprint association files (.equ)"))
                    .child(button("assign-equ-add", Icon::Folder, "+ Add .equ", Command::AddProjectEqu, false, true)),
            )
            .child(list)
    });
    div().absolute().inset_0().p(px(28.)).flex().occlude().bg(t.overlay_backdrop()).child(
        div().size_full().flex().flex_col().overflow_hidden().bg(t.panel()).border_1().border_color(t.rule()).text_size(px(11.))
            .child(div().flex().flex_wrap().flex_shrink_0().items_center().gap_3().px_3().py_1p5().bg(t.raise()).border_b_1().border_color(t.line())
                .child(icon(Icon::PlaceFootprint).size(px(15.)).text_color(t.accent()))
                .child(div().text_size(px(12.)).whitespace_nowrap().text_color(t.text()).child("Assign Footprints"))
                .child(search)
                .child(button("assign-equ", Icon::Folder, "Use .equ", Command::LoadEqu, false, !reading && missing > 0)
                    .tooltip(tooltip("Assign missing footprints using selected files once", None, t)))
                .child(
                    div()
                        .id("assign-project-equ")
                        .h(px(24.))
                        .px_2()
                        .gap_1()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .bg(if a.show_equ_list { t.active() } else { t.raise() })
                        .border_1()
                        .border_color(if a.show_equ_list { t.accent() } else { t.line() })
                        .text_color(if a.show_equ_list { t.text() } else { t.dim() })
                        .on_mouse_down(MouseButton::Left, click(Command::ToggleEquList))
                        .tooltip(tooltip("Edit the project's saved .equ association file list", None, t))
                        .child(SharedString::from(equ_label)),
                )
                .child(button("assign-load-cmp", Icon::Folder, "Import .cmp", Command::LoadCmp, false, true)
                    .tooltip(tooltip("Match footprint links by reference for review", None, t)))
                .child(button("assign-save-cmp", Icon::Save, "Export .cmp", Command::SaveCmp, false, true)
                    .tooltip(tooltip("Save footprint links including pending changes", None, t)))
                .child(switch("assign-filters", "Symbol filters", "Only footprints that the symbol's library suggests", a.by_symbol, Command::BySymbol))
                .child(switch("assign-pins", "Pin count", "Only footprints with as many pads as the symbol has pins", a.by_pins, Command::ByPins))
                .child(switch("assign-library", "Library", "Only the library chosen on the left", a.by_library, Command::ByLibrary))
                .child(div().flex_1().min_w_0().truncate().text_color(t.dim()).child(SharedString::from(suits)))
                .child(div().id("assign-close").p(px(3.)).cursor_pointer().hover(move |s| s.bg(t.hover())).tooltip(tooltip("Close", Some("Esc"), t))
                    .on_mouse_down(MouseButton::Left, click(Command::Close)).child(icon(Icon::Close).size(px(13.)).text_color(t.dim()))))
            .when_some(equ_drawer, |d, drawer| d.child(drawer))
            .child(div().flex_1().min_h_0().flex()
                .child(column().w(px(200.)).flex_shrink_0()
                    .child(head(format!("Libraries  {}", a.libraries.len()), a.focus == Focus::Libraries))
                    .child(libraries.flex_1().min_h_0()))
                .child(column().flex_1()
                    .child(head(if missing == 0 { format!("Parts  {}", a.items.len()) } else { format!("Parts  {}, {missing} without a footprint", a.items.len()) }, a.focus == Focus::Parts))
                    .child(parts.flex_1().min_h_0()))
                .child(column().flex_1()
                    .child(head(if reading { "Reading the libraries…".into() } else { format!("Footprints  {}", a.shown.len()) }, a.focus == Focus::Prints))
                    .when(!reading && a.shown.is_empty(), |d| d.child(div().p_2().text_color(t.dim()).child("No footprint passes the filters")))
                    .child(prints.flex_1().min_h_0())
                    .child(picture)))
            .child(div().flex().flex_shrink_0().items_center().gap_2().px_3().py_1p5().bg(t.raise()).border_t_1().border_color(t.line())
                .child(div().flex_1().min_w_0().truncate().text_color(color).child(SharedString::from(note)))
                .child(button("assign-back", Icon::ChevronUp, "", Command::Next(-1), false, missing > 0).tooltip(tooltip("Previous part without a footprint", None, t)))
                .child(button("assign-next", Icon::ChevronDown, "", Command::Next(1), false, missing > 0).tooltip(tooltip("Next part without a footprint", None, t)))
                .child(button("assign-auto", Icon::Agent, "Automatic", Command::Automatic, false, !reading && missing > 0)
                    .tooltip(tooltip("Use the project's association files, and symbols that name a single footprint", None, t)))
                .child(button("assign-clear", Icon::Delete, "Clear", Command::Clear, false, a.picked.iter().any(|&i| !a.of(i).is_empty())).tooltip(tooltip("Take the footprint from the parts chosen", Some("Del"), t)))
                .child(button("assign-clear-all", Icon::Delete, "Clear all", Command::ClearAll, false, missing < a.items.len()))
                .child(button("assign-undo", Icon::Undo, "", Command::Undo, false, a.can(false)).tooltip(tooltip("Undo", Some("Ctrl+Z"), t)))
                .child(button("assign-redo", Icon::Redo, "", Command::Redo, false, a.can(true)).tooltip(tooltip("Redo", Some("Ctrl+Y"), t)))
                .child(button("assign-give", Icon::Link, "Assign", Command::Assign, false, chosen.is_some()).tooltip(tooltip("Give the parts chosen this footprint", Some("Enter"), t)))
                .child(button("assign-apply", Icon::Check, "Apply", Command::Apply, true, pending > 0).tooltip(tooltip("Write to the schematic", Some("Ctrl+S"), t)))),
    )
}
