//! Board Statistics: what the board is made of, in numbers. The counting goes on beside the window,
//! as the copper of a large board takes a moment.
use super::*;
use crate::engine::statistics::{self as engine, Counting, Drill, Options, Statistics, Unit};
use std::sync::Arc;
use ui::{Icon, icon, tooltip};

pub(super) struct Counted {
    source: Arc<Counting>,
    found: Option<Result<Statistics, String>>,
    /// Which count is awaited. One that was asked for before it comes too late.
    asked: u64,
    /// The column that the holes are in order of, and whether the least is first.
    order: (usize, bool),
    json: bool,
    chosen: Option<Unit>,
    note: String,
    scroll: ScrollHandle,
}
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Command {
    Padless,
    BoardHoles,
    CopperHoles,
    Order(usize),
    Json,
    Units(Unit),
    Copy,
    Save,
    Close,
}

fn unit(mils: bool, chosen: Option<Unit>, json: bool) -> Unit {
    // KiCad's CLI offers inches and mm for JSON reports.
    match chosen.unwrap_or(if mils { Unit::Mils } else { Unit::Mm }) {
        Unit::Mils if json => Unit::Inch,
        u => u,
    }
}
fn name(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

impl KicadBloodPane {
    pub(super) fn open_statistics(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("Board Statistics works on boards".into());
        }
        let source = Arc::new(self.sheet()?.doc.counting()?);
        self.statistics = Some(Counted { source, found: None, asked: 0, order: (0, false), json: false, chosen: None, note: String::new(), scroll: ScrollHandle::new() });
        self.count_board(cx);
        Ok(())
    }
    fn count_board(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.statistics.as_mut() else { return };
        s.found = None;
        s.note.clear();
        s.asked += 1;
        let (source, asked, options) = (s.source.clone(), s.asked, self.count_options);
        let work = Arc::downgrade(&source);
        let count = cx.background_executor().spawn(async move { source.count(options) });
        cx.spawn(async move |this, cx| {
            let found = count.await;
            let _ = this.update(cx, |this, cx| {
                // The window may have been closed, and opened again for another board.
                let same = |s: &&mut Counted| s.asked == asked && std::ptr::eq(Arc::as_ptr(&s.source), work.as_ptr());
                if let Some(s) = this.statistics.as_mut().filter(same) {
                    s.found = Some(found);
                    s.arrange();
                    cx.notify();
                }
            });
        }).detach();
    }
    fn statistics_report(&mut self) -> Result<(PathBuf, String), String> {
        let path = self.sheet()?.doc.path().to_owned();
        let state = self.statistics.as_ref().ok_or("Report closed")?;
        let found = state.found.as_ref().ok_or("Still counting")?.as_ref().map_err(String::clone)?;
        let unit = unit(self.ui.status_bar.use_mils, state.chosen, state.json);
        let title = name(&path);
        let report = if state.json { found.json_report(unit, &title, &title) } else { found.report(unit, &title, &title) };
        Ok((path, report))
    }
    pub(super) fn statistics_key(&mut self, key: &str, cmd: bool, cx: &mut Context<Self>) {
        match key {
            "escape" => self.statistics_command(Command::Close, cx),
            "c" if cmd => self.statistics_command(Command::Copy, cx),
            "s" if cmd => self.statistics_command(Command::Save, cx),
            _ => {}
        }
    }
    fn statistics_command(&mut self, command: Command, cx: &mut Context<Self>) {
        cx.notify();
        let options = &mut self.count_options;
        match command {
            Command::Padless => options.padless = !options.padless,
            Command::BoardHoles => options.board_holes = !options.board_holes,
            Command::CopperHoles => options.copper_holes = !options.copper_holes,
            Command::Order(column) => {
                if let Some(s) = self.statistics.as_mut() {
                    s.order = (column, s.order != (column, true));
                    s.arrange();
                }
                return;
            }
            Command::Units(u) => {
                if let Some(s) = self.statistics.as_mut() {
                    s.chosen = Some(u);
                    s.note.clear();
                }
                return;
            }
            Command::Json => {
                if let Some(s) = self.statistics.as_mut() {
                    s.json = !s.json;
                    s.note.clear();
                }
                return;
            }
            Command::Close => {
                self.statistics = None;
                self.refocus = true;
                return;
            }
            Command::Copy | Command::Save => {
                let report = self.statistics_report();
                let Some(s) = self.statistics.as_mut() else { return };
                match report {
                    Err(e) => s.note = e,
                    Ok((_, text)) if command == Command::Copy => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        s.note = "Report copied".into();
                    }
                    Ok((path, text)) => return Self::save_statistics(&path, text, s.json, cx),
                }
                return;
            }
        }
        self.count_board(cx);
    }
    fn save_statistics(path: &Path, text: String, json: bool, cx: &mut Context<Self>) {
        let ext = if json { "json" } else { "txt" };
        let prompt = cx.prompt_for_new_path(path.parent().unwrap_or(Path::new(".")), Some(&format!("{}_report.{ext}", name(path))));
        cx.spawn(async move |this, cx| {
            let note = match prompt.await {
                Ok(Ok(None)) => return,
                Ok(Ok(Some(path))) => {
                    let shown = path.display().to_string();
                    match cx.background_executor().spawn(async move { std::fs::write(&path, text) }).await {
                        Ok(()) => format!("Saved {shown}"),
                        Err(e) => format!("{shown}: {e}"),
                    }
                }
                Ok(Err(e)) => e.to_string(),
                Err(e) => e.to_string(),
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = this.statistics.as_mut() {
                    s.note = note;
                    cx.notify();
                }
            });
        }).detach();
    }
}
impl Counted {
    /// The holes in the order chosen. Those that are alike in it stay as they were.
    fn arrange(&mut self) {
        let (column, least) = self.order;
        if let Some(Ok(found)) = self.found.as_mut() {
            found.drills.sort_by(|a, b| if least { a.order(b, column) } else { b.order(a, column) });
        }
    }
}

pub(super) fn render(s: &Counted, options: Options, mils: bool, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let t = *t;
    let unit = unit(mils, s.chosen, s.json);
    let click = |command| cx.listener(move |this, _: &MouseDownEvent, _, cx| this.statistics_command(command, cx));
    let switch = |id: &'static str, label: &'static str, on: bool, command| {
        div().id(id).flex().flex_shrink_0().items_center().gap_1().whitespace_nowrap().cursor_pointer().text_color(if on { t.text() } else { t.dim() })
            .on_mouse_down(MouseButton::Left, click(command))
            .child(div().w(px(13.)).h(px(13.)).flex_shrink_0().flex().items_center().justify_center().border_1().border_color(if on { t.accent() } else { t.dim() })
                .when(on, |d| d.bg(t.accent()).child(icon(Icon::Check).size(px(10.)).text_color(t.on_accent()))))
            .child(label)
    };
    let able = matches!(s.found, Some(Ok(_)));
    let button = |id: &'static str, glyph: Icon, label: &'static str, keys: &'static str, command: Command| {
        let fg = if able { t.text() } else { t.faint() };
        div().id(id).h(px(24.)).px_2().gap_1().flex().flex_shrink_0().items_center().whitespace_nowrap().bg(t.raise()).text_color(fg)
            .when(able, |d| d.cursor_pointer().hover(move |s| s.bg(t.hover())).on_mouse_down(MouseButton::Left, click(command)))
            .tooltip(tooltip(label, Some(keys), t))
            .child(icon(glyph).size(px(13.)).text_color(fg)).child(label)
    };
    let head = |label: &'static str| div().mt_3().pb_1().text_color(t.accent()).border_b_1().border_color(t.line()).child(label);
    let line = |label: String, value: String, strong: bool| {
        div().h(px(20.)).gap_3().flex().items_center().justify_between().whitespace_nowrap()
            .child(div().text_color(if strong { t.text() } else { t.dim() }).child(SharedString::from(label)))
            .child(div().text_color(t.text()).child(SharedString::from(value)))
    };
    let counts = |names: &[&str], n: &[usize]| names.iter().zip(n).map(|(k, n)| line(k.to_string(), n.to_string(), false)).collect::<Vec<_>>();
    let body = div().id("statistics-body").flex_1().min_h_0().overflow_y_scroll().track_scroll(&s.scroll).px_4().pb_4();
    let body = match &s.found {
        None => body.child(div().pt_4().text_color(t.dim()).child("Counting…")),
        Some(Err(e)) => body.child(div().pt_4().text_color(t.warn()).child(SharedString::from(e.clone()))),
        Some(Ok(found)) => {
            let side = |cells: [String; 4], top: bool| {
                let [name, rest @ ..] = cells;
                div().h(px(20.)).flex().items_center().whitespace_nowrap().text_color(if top { t.dim() } else { t.text() })
                    .child(div().flex_1().min_w_0().text_color(t.dim()).child(SharedString::from(name)))
                    .children(rest.map(|c| div().w(px(68.)).flex_shrink_0().text_right().child(SharedString::from(c))))
            };
            let parts = |name: &str, [a, b]: [usize; 2]| side([name.into(), a.to_string(), b.to_string(), (a + b).to_string()], false);
            let whole = [0, 1].map(|i| found.parts.iter().map(|p| p[i]).sum::<usize>());
            // Numbers and sizes line up on the right, words on the left.
            let wide = [56., 60., 96., 96., 60., 60., 130., 130.];
            let right = |c: usize| matches!(c, 0 | 2 | 3);
            let holes = div().mt_3().child(div().pb_1().text_color(t.accent()).child("Drill holes"))
                .child(div().h(px(24.)).flex().items_center().bg(t.raise()).border_b_1().border_color(t.line()).whitespace_nowrap()
                    .children(Drill::COLUMNS.iter().enumerate().map(|(c, label)| {
                        let on = s.order.0 == c;
                        div().id(("statistics-order", c)).w(px(wide[c])).h_full().px_2().gap_1().flex().flex_shrink_0().items_center().cursor_pointer()
                            .when(right(c), |d| d.justify_end())
                            .text_color(if on { t.accent() } else { t.dim() }).hover(move |s| s.bg(t.hover()))
                            .on_mouse_down(MouseButton::Left, click(Command::Order(c)))
                            .child(*label)
                            .when(on, |d| d.child(icon(if s.order.1 { Icon::ChevronUp } else { Icon::ChevronDown }).size(px(10.)).text_color(t.accent())))
                    })))
                .when(found.drills.is_empty(), |d| d.child(div().p_2().text_color(t.dim()).child("The board has no holes")))
                .children(found.drills.iter().map(|d| {
                    div().h(px(21.)).flex().items_center().whitespace_nowrap().border_b_1().border_color(t.line())
                        .children(d.cells(unit).into_iter().enumerate().map(|(c, cell)| {
                            div().w(px(wide[c])).px_2().flex_shrink_0().truncate().text_color(t.text()).when(right(c), |d| d.text_right()).child(SharedString::from(cell))
                        }))
                }));
            let whole_board = found.board(unit).into_iter().chain(found.density_lines(unit)).map(|(k, v)| line(k.to_owned(), v, false));
            body.child(div().flex().gap_8()
                    .child(div().flex_1().min_w_0().child(head("Board")).children(whole_board)
                        .child(head("Components"))
                        .child(side(["".into(), "Front".into(), "Back".into(), "Total".into()], true))
                        .children(engine::PARTS.iter().zip(found.parts).map(|(k, n)| parts(k, n)))
                        .child(parts("Total", whole)))
                    .child(div().w(px(230.)).flex_shrink_0().child(head("Pads")).children(counts(&engine::PADS, &found.pads))
                        .child(line("Total".into(), found.pads.iter().sum::<usize>().to_string(), true))
                        .children(counts(&engine::SPECIAL, &found.special))
                        .child(head("Vias")).children(counts(&engine::VIAS, &found.vias))
                        .child(line("Total".into(), found.vias.iter().sum::<usize>().to_string(), true))))
                .child(holes)
        }
    };
    div().absolute().inset_0().p(px(28.)).flex().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div().w(px(740.)).max_w_full().h_full().flex().flex_col().overflow_hidden().bg(t.panel()).border_1().border_color(t.rule()).text_size(px(11.))
            .child(div().flex().flex_shrink_0().items_center().gap_2().px_3().py_1p5().bg(t.raise()).border_b_1().border_color(t.line())
                .child(icon(Icon::Table).size(px(15.)).text_color(t.accent()))
                .child(div().flex_1().text_size(px(12.)).text_color(t.text()).child("Board Statistics"))
                .children([("mm", Unit::Mm), ("in", Unit::Inch), ("mils", Unit::Mils)].into_iter()
                    .filter(|(_, u)| !s.json || *u != Unit::Mils)
                    .map(|(label, u)| {
                        div().id(label).px_2().py_1().flex_shrink_0().cursor_pointer()
                            .when(unit == u, |d| d.bg(t.accent()).text_color(t.on_accent()))
                            .when(unit != u, |d| d.text_color(t.text()).hover(move |h| h.bg(t.hover())))
                            .on_mouse_down(MouseButton::Left, click(Command::Units(u))).child(label)
                    }))
                .child(div().id("statistics-close").p(px(3.)).cursor_pointer().hover(move |s| s.bg(t.hover())).tooltip(tooltip("Close", Some("Esc"), t))
                    .on_mouse_down(MouseButton::Left, click(Command::Close)).child(icon(Icon::Close).size(px(13.)).text_color(t.dim()))))
            .child(div().flex().flex_wrap().flex_shrink_0().gap_4().px_4().py_2().border_b_1().border_color(t.line())
                .child(switch("statistics-padless", "Leave out footprints without pads", options.padless, Command::Padless))
                .child(switch("statistics-board-holes", "Subtract holes from board area", options.board_holes, Command::BoardHoles))
                .child(switch("statistics-copper-holes", "Subtract holes from copper areas", options.copper_holes, Command::CopperHoles)))
            .child(body)
            .child(div().flex().flex_wrap().flex_shrink_0().items_center().gap_2().px_3().py_1p5().bg(t.raise()).border_t_1().border_color(t.line())
                .child(div().flex_1().min_w_0().truncate().text_color(t.dim()).child(SharedString::from(s.note.clone())))
                .child(switch("statistics-json", "JSON", s.json, Command::Json))
                .child(button("statistics-copy", Icon::Copy, "Copy report", "Ctrl+C", Command::Copy))
                .child(button("statistics-save", Icon::Save, "Save report", "Ctrl+S", Command::Save))),
    )
}

#[core::prelude::v1::test]
fn report_units_follow_the_editor_until_chosen() {
    assert_eq!(unit(false, None, false), Unit::Mm);
    assert_eq!(unit(true, None, false), Unit::Mils);
    assert_eq!(unit(true, None, true), Unit::Inch);
    assert_eq!(unit(false, Some(Unit::Inch), false), Unit::Inch);
    assert_eq!(unit(true, Some(Unit::Mm), true), Unit::Mm);
    assert_eq!(unit(false, Some(Unit::Mils), true), Unit::Inch);
}
