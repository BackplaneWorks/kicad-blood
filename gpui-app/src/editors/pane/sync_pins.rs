//! Sync Sheet Pins: the pins of every sheet beside the hierarchical labels inside it, and what
//! makes the two agree. A pin and a label go together when name and direction are the same.
use super::*;
use crate::editors::library::natural;
use crate::editors::sexpr::{Sexpr, atom, list, quote};
use std::collections::BTreeSet;
use ui::{Icon, icon};

/// A pin, or all labels of one name.
#[derive(Clone, Debug, PartialEq)]
struct Port {
    name: String,
    shape: String,
    uuids: Vec<String>,
}
#[derive(Default)]
struct Row {
    /// Where the sheet symbol is, and which it is.
    file: PathBuf,
    uuid: String,
    name: String,
    /// The file inside, when it is there.
    inside: Option<PathBuf>,
    /// How many sheet symbols show that file.
    shown: usize,
    /// Labels without a pin, and pins without a label.
    ports: [Vec<Port>; 2],
    same: Vec<String>,
}
#[derive(Default)]
pub(super) struct Sync {
    rows: Vec<Row>,
    at: usize,
    chosen: [BTreeSet<usize>; 2],
    note: String,
    bad: bool,
    scroll: ScrollHandle,
}
const LABELS: usize = 0;
const PINS: usize = 1;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Sheet(usize),
    Choose(usize, usize),
    AddPins,
    PlaceLabels,
    /// The pin gets the name and direction of the label, or the other way round.
    PinTakes,
    LabelTakes,
    DeletePins,
    DeleteLabels,
    Undo(bool),
    Close,
}

fn uuid(n: &Sexpr) -> String {
    n.get("uuid").map(|u| u.arg(0)).unwrap_or_default()
}
fn read(name: &str) -> String {
    name.replace("{slash}", "/")
}
fn s(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
/// The labels of `inside` without a pin on `sheet`, its pins without a label, and the names of the rest.
fn compare(sheet: &Sexpr, inside: &Sexpr) -> ([Vec<Port>; 2], Vec<String>) {
    let mut labels: Vec<(Port, BTreeSet<String>)> = vec![];
    for l in inside.all("hierarchical_label") {
        let shape = l.get("shape").map_or("input".into(), |s| s.arg(0));
        match labels.iter_mut().find(|p| p.0.name == l.arg(0)) {
            Some(p) => {
                p.0.uuids.push(uuid(l));
                p.1.insert(shape);
            }
            None => labels.push((Port { name: l.arg(0), shape: shape.clone(), uuids: vec![uuid(l)] }, [shape].into())),
        }
    }
    let pins = sheet.all("pin").map(|p| Port { name: p.arg(0), shape: p.arg(1), uuids: vec![uuid(p)] });
    let (met, mut pins): (Vec<Port>, Vec<Port>) = pins.partition(|p| labels.iter().any(|l| l.0.name == p.name && l.1.contains(&p.shape)));
    let mut same: Vec<String> = met.into_iter().map(|p| p.name).collect();
    let mut labels: Vec<Port> = labels.into_iter().map(|l| l.0).filter(|l| !same.contains(&l.name)).collect();
    labels.sort_by_cached_key(|p| natural(&p.name));
    pins.sort_by_cached_key(|p| natural(&p.name));
    same.sort_by_cached_key(|n| natural(n));
    ([labels, pins], same)
}
/// `item`, a pin or a label, under this name and with this direction.
fn become_like(item: &mut Sexpr, like: &Port) {
    if item.key() == "pin" {
        item.items_mut()[2] = atom(&like.shape);
    } else {
        item.set(list("shape", [atom(&like.shape)]));
    }
    item.items_mut()[1] = quote(&like.name);
}

impl Row {
    fn off(&self) -> usize {
        self.ports.iter().map(Vec::len).sum()
    }
}
impl Sync {
    /// The chosen ones, or all when none is.
    fn wanted(&self, side: usize) -> Vec<Port> {
        let Some(row) = self.rows.get(self.at) else { return vec![] };
        let all = row.ports[side].iter().enumerate();
        all.filter(|(i, _)| self.chosen[side].is_empty() || self.chosen[side].contains(i)).map(|(_, p)| p.clone()).collect()
    }
    /// The one label and the one pin that are chosen.
    fn pair(&self) -> Option<[Port; 2]> {
        let row = self.rows.get(self.at)?;
        let one = |side: usize| Some(row.ports[side][*self.chosen[side].first().filter(|_| self.chosen[side].len() == 1)?].clone());
        Some([one(LABELS)?, one(PINS)?])
    }
    fn go(&mut self, at: usize) {
        self.at = at.min(self.rows.len().saturating_sub(1));
        self.chosen = Default::default();
        self.scroll.scroll_to_item(self.at);
    }
    fn choose(&mut self, side: usize, i: usize) {
        let there = !self.chosen[side].remove(&i);
        if there {
            self.chosen[side].insert(i);
        }
        // Its namesake differs in direction alone, so the two are one matter.
        let ports = &self.rows[self.at].ports;
        let Some(name) = ports[side].get(i).map(|p| &p.name) else { return };
        if let Some(other) = ports[1 - side].iter().position(|p| p.name == *name) {
            if there { self.chosen[1 - side].insert(other); } else { self.chosen[1 - side].remove(&other); }
        }
    }
    fn can(&self, action: Action) -> bool {
        let Some(row) = self.rows.get(self.at) else { return false };
        row.inside.is_some() && match action {
            Action::AddPins => !row.ports[LABELS].is_empty(),
            Action::PlaceLabels => !row.ports[PINS].is_empty(),
            Action::PinTakes | Action::LabelTakes => self.pair().is_some(),
            Action::DeletePins => !self.chosen[PINS].is_empty(),
            Action::DeleteLabels => !self.chosen[LABELS].is_empty(),
            _ => true,
        }
    }
}

impl KicadBloodPane {
    fn sync_rows(&mut self) -> Result<Vec<Row>, String> {
        let sheets = self.sheets_now()?;
        let mut rows = vec![];
        for (file, page) in &sheets {
            for sheet in page.all("sheet") {
                let field = |names: [&str; 2]| sheet.all("property").find(|p| names.contains(&p.arg(0).as_str())).map(|p| p.arg(1)).unwrap_or_default();
                let to = file.parent().unwrap_or(Path::new("")).join(field(["Sheetfile", "Sheet file"]));
                let inside = sheets.iter().find(|s| is_file(&s.0, &to));
                let (ports, same) = inside.map(|i| compare(sheet, &i.1)).unwrap_or_default();
                let name = field(["Sheetname", "Sheet name"]);
                rows.push(Row { file: file.clone(), uuid: uuid(sheet), name, inside: inside.map(|i| i.0.clone()), shown: 0, ports, same });
            }
        }
        for i in 0..rows.len() {
            rows[i].shown = rows.iter().filter(|r| r.inside.is_some() && r.inside == rows[i].inside).count();
        }
        Ok(rows)
    }
    pub(super) fn open_sync(&mut self) -> Result<(), String> {
        self.schematic_only()?;
        let rows = self.sync_rows()?;
        if rows.is_empty() {
            return Err("This schematic has no sheets inside it".into());
        }
        // The sheet that is selected, or the one on screen, or else the first with something to do.
        let s = self.sheet()?;
        let here = s.doc.path().to_owned();
        let picked: Vec<String> = s.whole_selection().into_iter().filter_map(|id| s.doc.uuid(id).ok()).collect();
        let at = rows.iter().position(|r| picked.iter().any(|u| u.eq_ignore_ascii_case(&r.uuid)))
            .or_else(|| rows.iter().position(|r| r.off() > 0 && r.inside.as_deref().is_some_and(|f| is_file(f, &here))))
            .or_else(|| rows.iter().position(|r| r.off() > 0));
        let mut sync = Sync { rows, ..Default::default() };
        sync.go(at.unwrap_or(0));
        self.sync_pins = Some(sync);
        Ok(())
    }
    pub(super) fn sync_key(&mut self, key: &str, cmd: bool, shift: bool, cx: &mut Context<Self>) {
        let Some(s) = self.sync_pins.as_ref() else { return };
        let action = match key {
            "escape" | "enter" => Action::Close,
            "up" => Action::Sheet(s.at.saturating_sub(1)),
            "down" => Action::Sheet(s.at + 1),
            "z" if cmd => Action::Undo(shift),
            "y" if cmd => Action::Undo(true),
            _ => return,
        };
        self.sync_action(action, cx);
    }
    pub(super) fn sync_action(&mut self, action: Action, cx: &mut Context<Self>) {
        cx.notify();
        let Some(s) = self.sync_pins.as_mut() else { return };
        s.note.clear();
        s.bad = false;
        match action {
            Action::Sheet(at) => return s.go(at),
            Action::Choose(side, i) => return s.choose(side, i),
            Action::Close => {
                self.sync_pins = None;
                self.refocus = true;
                return;
            }
            _ if !s.can(action) => return,
            _ => {}
        }
        if action == Action::PlaceLabels {
            let gone = self.labels_for_pins();
            self.sync_pins = None;
            self.refocus = true;
            self.say(gone);
            self.sync();
            return;
        }
        let done = match action {
            Action::Undo(redo) => self.history(redo).map(|_| self.message.take().unwrap_or_default()),
            _ => self.make_agree(action),
        };
        let done = done.and_then(|note| Ok((note, self.sync_rows()?)));
        let Some(s) = self.sync_pins.as_mut() else { return };
        match done {
            Ok((note, rows)) => {
                let old = s.rows.get(s.at).map(|r| r.uuid.clone());
                s.rows = rows;
                s.go(s.rows.iter().position(|r| Some(&r.uuid) == old.as_ref()).unwrap_or(s.at));
                s.note = note;
            }
            Err(e) => (s.note, s.bad) = (e, true),
        }
        self.sync();
    }
    /// Go into the sheet, where each click puts the label for the next pin.
    fn labels_for_pins(&mut self) -> Result<(), String> {
        let now = self.sync_pins.as_ref().ok_or("The window was closed")?;
        let left: Vec<(String, String)> = now.wanted(PINS).into_iter().map(|p| (p.name, p.shape)).collect();
        let row = &now.rows[now.at];
        let (file, key) = (row.inside.clone().ok_or("The file of this sheet is not there")?, row.uuid.clone());
        let node = self.hierarchy.tree.as_ref().and_then(|t| t.nodes.iter().find(|n| n.sheet_uuid.eq_ignore_ascii_case(&key) && is_file(&n.file, &file)));
        let copy = node.map(|n| n.instance_path.clone());
        self.activate_schematic_sync(&file, copy.as_deref())?;
        self.show_active_copy()?;
        self.sheet()?.tools.set_mode(Mode::Inside { left });
        self.message = None;
        Ok(())
    }
    /// One change to a sheet symbol or to the labels inside it, and what was done.
    fn make_agree(&mut self, action: Action) -> Result<String, String> {
        let now = self.sync_pins.as_ref().ok_or("The window was closed")?;
        let row = &now.rows[now.at];
        let (outer, key, name) = (row.file.clone(), row.uuid.clone(), row.name.clone());
        let inner = row.inside.clone().ok_or("The file of this sheet is not there")?;
        let mut labels = now.wanted(LABELS);
        let (pins, pair) = (now.wanted(PINS), now.pair());
        // The sheet symbol as the file has it.
        let symbol = |doc: &mut Document| -> Result<Sexpr, String> {
            let tree = crate::editors::sexpr::parse(&doc.text()?).map_err(|e| e.to_string())?;
            tree.all("sheet").find(|n| uuid(n).eq_ignore_ascii_case(&key)).cloned().ok_or_else(|| "The sheet is gone".into())
        };
        match action {
            Action::AddPins => {
                let had = |l: &Port| row.ports[PINS].iter().any(|p| p.name == l.name);
                let other = labels.iter().find(|l| had(l)).map(|l| read(&l.name));
                labels.retain(|l| !had(l));
                if labels.is_empty() {
                    return Err(format!("{} has a pin already, only its direction differs. Take over the label or the pin", other.unwrap_or_default()));
                }
                let n = labels.len();
                let labels: Vec<_> = labels.into_iter().map(|l| (l.name, l.shape)).collect();
                self.on_sheets(&[outer], |_, doc| {
                    let id = doc.find(&key)?;
                    doc.apply(&Edit::SheetPins { id, labels: labels.clone() }).map(|_| ())
                })?;
                Ok(format!("{n} pin{} added to {name}", s(n)))
            }
            Action::PinTakes => {
                let [label, pin] = pair.ok_or("Choose one label and one pin")?;
                self.on_sheets(&[outer], |_, doc| {
                    let mut sheet = symbol(doc)?;
                    if sheet.all("pin").any(|p| p.arg(0) == label.name && uuid(p) != pin.uuids[0]) {
                        return Err(format!("{name} has another pin {}", read(&label.name)));
                    }
                    let own = sheet.items_mut().iter_mut().find(|n| n.key() == "pin" && uuid(n) == pin.uuids[0]).ok_or("The pin is gone")?;
                    become_like(own, &label);
                    doc.rewrite("Sync sheet pin", &[sheet])
                })?;
                Ok(format!("The pin {} is now {}", read(&pin.name), now_like(&pin, &label)))
            }
            Action::LabelTakes => {
                let [label, pin] = pair.ok_or("Choose one label and one pin")?;
                self.on_sheets(&[inner], |_, doc| {
                    let tree = crate::editors::sexpr::parse(&doc.text()?).map_err(|e| e.to_string())?;
                    let mut own: Vec<Sexpr> = tree.all("hierarchical_label").filter(|l| label.uuids.contains(&uuid(l))).cloned().collect();
                    own.iter_mut().for_each(|l| become_like(l, &pin));
                    doc.rewrite("Sync label to sheet pin", &own)
                })?;
                let n = label.uuids.len();
                Ok(format!("{n} label{} {} now {}", s(n), read(&label.name), now_like(&label, &pin)))
            }
            Action::DeletePins => {
                let n = pins.len();
                self.on_sheets(&[outer], |_, doc| {
                    let mut sheet = symbol(doc)?;
                    sheet.items_mut().retain(|c| c.key() != "pin" || !pins.iter().any(|p| p.uuids.contains(&uuid(c))));
                    doc.rewrite("Delete sheet pins", &[sheet])
                })?;
                Ok(format!("{n} pin{} of {name} deleted", s(n)))
            }
            Action::DeleteLabels => {
                let all: Vec<String> = labels.into_iter().flat_map(|l| l.uuids).collect();
                self.on_sheets(&[inner], |_, doc| {
                    let ids = all.iter().map(|u| doc.find(u)).collect::<Result<Vec<_>, _>>()?;
                    doc.apply(&Edit::Delete { ids }).map(|_| ())
                })?;
                Ok(format!("{} label{} inside {name} deleted", all.len(), s(all.len())))
            }
            _ => Ok(String::new()),
        }
    }
}

fn now_like(old: &Port, new: &Port) -> String {
    let way = direction(&new.shape);
    if old.name == new.name { way.to_owned() } else { format!("{}, {way}", read(&new.name)) }
}
/// What KiCad's users read for a direction.
fn direction(shape: &str) -> &str {
    match shape {
        "tri_state" => "tri-state",
        other => other,
    }
}

pub(super) fn render(v: &Sync, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let click = |action: Action| cx.listener(move |this, _: &MouseDownEvent, _, cx| {
        cx.stop_propagation();
        this.sync_action(action, cx)
    });
    let line = |id: (&'static str, usize), on: bool, action: Action| {
        div().id(id).h(px(25.)).flex_shrink_0().px_2().flex().items_center().gap_2().cursor_pointer()
            .when(on, |d| d.bg(t.active())).hover(|s| s.bg(t.hover())).on_mouse_down(MouseButton::Left, click(action))
    };
    let mut sheets = div().id("sync-sheets").track_scroll(&v.scroll).w(px(200.)).flex_shrink_0().overflow_y_scroll().border_r_1().border_color(t.line()).py_1();
    for (i, row) in v.rows.iter().enumerate() {
        let (mark, colour) = match (&row.inside, row.off()) {
            (None, _) => ("no file".to_owned(), t.warn()),
            (_, 0) => (String::new(), t.dim()),
            (_, n) => (n.to_string(), t.warn()),
        };
        sheets = sheets.child(
            line(("sync-sheet", i), i == v.at, Action::Sheet(i))
                .child(icon(Icon::Sheet).size(px(13.)).flex_shrink_0().text_color(t.dim()))
                .child(div().flex_1().min_w_0().truncate().child(row.name.clone()))
                .child(div().flex_shrink_0().text_color(colour).child(mark))
                .when(row.inside.is_some() && row.off() == 0, |d| d.child(icon(Icon::Check).size(px(12.)).flex_shrink_0().text_color(t.dim()))),
        );
    }
    let button = |id: &'static str, name: String, sign: Icon, action: Action| {
        let on = v.can(action);
        let fg = if on { t.text() } else { t.dim() };
        div().id(id).flex().items_center().gap_1().px_2().h(px(24.)).bg(t.raise()).text_color(fg)
            .when(on, |d| d.cursor_pointer().hover(|s| s.bg(t.hover())).on_mouse_down(MouseButton::Left, click(action)))
            .child(icon(sign).size(px(12.)).text_color(if on { t.accent() } else { t.dim() })).child(name)
    };
    let row = v.rows.get(v.at);
    let count = |side: usize| match (v.chosen[side].len(), row.map_or(0, |r| r.ports[side].len())) {
        (0, all) if all > 1 => format!("all {all} as"),
        (n, _) if n > 1 => format!("{n} as"),
        _ => "as".to_owned(),
    };
    let one = |side: usize| count(side) == "as";
    let side = |side: usize, title: &'static str, none: &'static str, sign: Icon| {
        let ports = row.map(|r| &r.ports[side][..]).unwrap_or_default();
        let id = ["sync-label", "sync-pin"][side];
        let mut all = div().id(["sync-labels", "sync-pins"][side]).flex_1().min_h_0().overflow_y_scroll().bg(t.bg()).border_1().border_color(t.line());
        for (i, p) in ports.iter().enumerate() {
            let shape = match p.uuids.len() {
                1 => direction(&p.shape).to_owned(),
                n => format!("{} · {n} labels", direction(&p.shape)),
            };
            all = all.child(
                line((id, i), v.chosen[side].contains(&i), Action::Choose(side, i))
                    .child(icon(sign).size(px(13.)).flex_shrink_0().text_color(t.accent()))
                    .child(div().flex_1().min_w_0().truncate().child(read(&p.name)))
                    .child(div().flex_shrink_0().text_color(t.dim()).child(shape)),
            );
        }
        if ports.is_empty() {
            all = all.child(div().p_2().text_color(t.dim()).child(none));
        }
        div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_1().child(div().text_color(t.dim()).child(title)).child(all)
    };
    let gone = row.is_some_and(|r| r.inside.is_none());
    let sides = div().flex_1().min_h_0().flex().gap_3()
        .child(
            side(LABELS, "Labels inside without a pin", if gone { "The file of this sheet is not there" } else { "Every label has its pin" }, Icon::HierLabel).child(
                div().h(px(52.)).flex_shrink_0().flex().flex_wrap().content_start().gap_1()
                    .child(button("sync-add-pins", format!("Add {} pin{}", count(LABELS), if one(LABELS) { "" } else { "s" }), Icon::Plus, Action::AddPins))
                    .child(button("sync-pin-takes", "Use for the pin".into(), Icon::ChevronRight, Action::PinTakes))
                    .child(button("sync-delete-labels", "Delete".into(), Icon::Delete, Action::DeleteLabels)),
            ),
        )
        .child(
            side(PINS, "Pins without a label inside", if gone { "" } else { "Every pin has its label" }, Icon::SheetPin).child(
                div().h(px(52.)).flex_shrink_0().flex().flex_wrap().content_start().gap_1()
                    .child(button("sync-place-labels", format!("Place {} label{}", count(PINS), if one(PINS) { "" } else { "s" }), Icon::Plus, Action::PlaceLabels))
                    .child(button("sync-label-takes", "Use for the label".into(), Icon::ChevronLeft, Action::LabelTakes))
                    .child(button("sync-delete-pins", "Delete".into(), Icon::Delete, Action::DeletePins)),
            ),
        );
    let same = row.map(|r| &r.same[..]).unwrap_or_default();
    let agree = match same.len() {
        0 => "No pin and label agree yet".to_owned(),
        n => format!("{n} agree{}: {}", if n == 1 { "s" } else { "" }, same.iter().map(|n| read(n)).collect::<Vec<_>>().join(", ")),
    };
    let shared = row.filter(|r| r.shown > 1).map(|r| format!("{} sheets show this file. A change to its labels is in all of them.", r.shown));
    let (say, colour) = match (v.note.is_empty(), v.bad) {
        (true, _) => ("Choose a label and a pin to give one the name and direction of the other", t.dim()),
        (_, false) => (v.note.as_str(), t.text()),
        _ => (v.note.as_str(), t.warn()),
    };
    div().absolute().inset_0().flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div()
            .w(px(860.))
            .max_w(relative(0.96))
            .h(px(480.))
            .max_h(relative(0.94))
            .flex()
            .flex_col()
            .bg(t.panel())
            .border_1()
            .border_color(t.rule())
            .text_size(px(12.))
            .child(div().flex().items_center().gap_2().p_3().bg(t.raise()).child(icon(Icon::SheetPin).size(px(16.)).text_color(t.accent())).child("Sync Sheet Pins"))
            .child(
                div().flex_1().min_h_0().flex().child(sheets).child(
                    div().flex_1().min_w_0().flex().flex_col().gap_2().p_3().child(sides)
                        .child(div().text_color(t.dim()).truncate().child(agree))
                        .children(shared.map(|s| div().text_color(t.warn()).child(s))),
                ),
            )
            .child(
                div().flex().items_center().gap_2().p_2().border_t_1().border_color(t.line())
                    .child(div().flex_1().min_w_0().px_1().truncate().text_color(colour).child(say.to_owned()))
                    .child(
                        div().id("sync-close").cursor_pointer().flex().items_center().gap_1().px_3().py_1().bg(t.accent()).text_color(t.on_accent())
                            .on_mouse_down(MouseButton::Left, click(Action::Close)).child("Close"),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editors::sexpr::parse;
    use core::prelude::v1::test;

    fn pair() -> ([Vec<Port>; 2], Vec<String>) {
        let sheet = parse(r#"(sheet (pin "A" input (uuid "1")) (pin "B" input (uuid "2")) (pin "OLD" output (uuid "3")))"#).unwrap();
        let inside = parse(
            r#"(kicad_sch (hierarchical_label "A" (shape input) (uuid "a")) (hierarchical_label "A" (shape output) (uuid "b"))
            (hierarchical_label "B" (shape output) (uuid "c")) (hierarchical_label "N10" (shape passive) (uuid "d")) (hierarchical_label "N2" (shape passive) (uuid "e")))"#,
        );
        compare(&sheet, &inside.unwrap())
    }
    #[test]
    fn name_and_direction_have_to_agree() {
        let ([labels, pins], same) = pair();
        let names = |p: &[Port]| p.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&labels), ["B", "N2", "N10"]);
        assert_eq!(names(&pins), ["B", "OLD"]);
        assert_eq!(same, ["A"]);
    }
    #[test]
    fn a_namesake_is_chosen_along() {
        let (ports, same) = pair();
        let row = Row { ports, same, inside: Some("x".into()), ..Default::default() };
        let mut s = Sync { rows: vec![row], ..Default::default() };
        assert_eq!(s.wanted(LABELS).len(), 3);
        assert!(!s.can(Action::PinTakes) && !s.can(Action::DeletePins));
        s.choose(PINS, 0);
        assert_eq!(s.pair().unwrap()[LABELS].shape, "output");
        s.choose(LABELS, 0);
        assert!(s.pair().is_none() && s.chosen == <[BTreeSet<usize>; 2]>::default());
        s.choose(LABELS, 1);
        s.choose(PINS, 1);
        assert_eq!(s.pair().map(|p| p.map(|p| p.name)), Some(["N2".to_owned(), "OLD".into()]));
    }
    #[test]
    fn one_becomes_like_the_other() {
        let like = Port { name: "NEW".into(), shape: "tri_state".into(), uuids: vec![] };
        let mut pin = parse(r#"(pin "OLD" output (at 1 2 0))"#).unwrap();
        let mut label = parse(r#"(hierarchical_label "OLD" (shape output) (at 1 2 0))"#).unwrap();
        become_like(&mut pin, &like);
        become_like(&mut label, &like);
        assert_eq!(pin.compact(), r#"(pin "NEW" tri_state (at 1 2 0))"#);
        assert_eq!(label.compact(), r#"(hierarchical_label "NEW" (shape tri_state) (at 1 2 0))"#);
    }
}
