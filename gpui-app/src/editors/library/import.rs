//! Import Graphics in a symbol or a footprint: a DXF or SVG file becomes its own lines and areas.
use super::*;
use crate::engine::drawing_import::{Drawing, Manner};

const FILE: &str = "File";
const UNIT: &str = "Its unit";
const SCALE: &str = "Scale";
const WIDE: &str = "Or this wide";
const LAYER: &str = "On layer";
const WIDTH: &str = "Line width";
const GAP: &str = "Close gaps up to";
const HOLD: &str = "At X, Y goes";
const UNITS: &[&str] = &["millimetres", "inches", "mils", "centimetres", "feet"];
const LONG: [f64; 5] = [1., 25.4, 0.0254, 10., 304.8];
const HOLDS: &[&str] = &["its middle", "its origin"];
/// More than this is shown before it is placed as the box around it.
const SHOWN: usize = 5000;

pub(super) struct Import {
    symbols: bool,
    fields: Vec<Field>,
    /// The file and the length of its unit that `drawing` is of.
    of: (String, f64),
    drawing: Option<Result<Drawing, String>>,
    /// What would be placed, in the units of the canvas.
    pub(super) ghost: Vec<Item>,
    pub(super) outcome: Result<String, String>,
}

/// A name as a file manager or a terminal copies it.
fn plain(text: &str) -> String {
    let text = text.trim().trim_matches(['"', '\'']);
    let text = text.strip_prefix("file://").unwrap_or(text);
    match (text.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => text.to_owned(),
    }
}

/// An item of a board or a sheet as a footprint or a symbol has it.
fn own(mut n: Sexpr, symbols: bool, place: XY) -> Sexpr {
    if symbols {
        // Up is more here, and items have no identity.
        transform(&mut n, &|[x, y]| [x + place[0], place[1] - y], 0.);
        n.items_mut().retain(|c| !matches!(c.key(), "uuid" | "exclude_from_sim"));
        if n.key() == "text" {
            if let Some(at) = n.get_mut("at") {
                // In tenths of a degree.
                let turn = at.num(2).unwrap_or(0.) * 10.;
                at.items_mut()[3] = num(turn);
            }
        }
        return n;
    }
    transform(&mut n, &|[x, y]| [x + place[0], y + place[1]], 0.);
    let key = n.key().replacen("gr_", "fp_", 1);
    n.items_mut()[0] = atom(&key);
    if key == "fp_text" {
        n.items_mut().insert(1, atom("user"));
    }
    n
}

impl Import {
    pub(super) fn new(symbols: bool, layer: &str) -> Self {
        let row = |label: &str, kind, value: &str| Field { label: label.into(), path: vec![], index: 0, kind, value: value.into() };
        let mut fields = vec![
            row(FILE, FieldKind::Text, ""),
            row(SCALE, FieldKind::Number, "1"),
            row(WIDE, FieldKind::Optional, ""),
            row(LAYER, FieldKind::Choice(footprint_editor::LAYERS), layer),
            // On a symbol 0 is a line of the usual width.
            row(WIDTH, FieldKind::Number, if symbols { "0" } else { "0.12" }),
            row(GAP, FieldKind::Optional, ""),
            row(HOLD, FieldKind::Choice(HOLDS), HOLDS[0]),
            row("X", FieldKind::Number, "0"),
            row("Y", FieldKind::Number, "0"),
        ];
        if symbols {
            fields.retain(|f| f.label != LAYER);
        }
        Self { symbols, fields, of: Default::default(), drawing: None, ghost: vec![], outcome: Err("Choose a file, or type its name".into()) }
    }
    pub(super) fn rows(&self) -> &[Field] {
        &self.fields
    }
    fn value(&self, label: &str) -> &str {
        self.fields.iter().find(|f| f.label == label).map_or("", |f| f.value.as_str())
    }
    /// A value was typed or chosen.
    pub(super) fn set(&mut self, i: usize, value: &str) {
        if let Some(f) = self.fields.get_mut(i) {
            f.value = value.trim().to_owned();
        }
        self.settle();
    }
    fn settle(&mut self) {
        let file = plain(self.value(FILE));
        let other = file != self.of.0;
        // The unit that was chosen is for the file before.
        let unit = UNITS.iter().position(|u| *u == self.value(UNIT)).filter(|_| !other).unwrap_or(0);
        let of = (file, LONG[unit]);
        if of != self.of {
            let path = Path::new(&of.0);
            self.drawing = path.is_file().then(|| Drawing::open(path, of.1));
            self.of = of;
            if other {
                self.fields.retain(|f| f.label != UNIT);
                if matches!(&self.drawing, Some(Ok(d)) if d.dxf && !d.sized) {
                    let unit = Field { label: UNIT.into(), path: vec![], index: 0, kind: FieldKind::Choice(UNITS), value: UNITS[0].into() };
                    self.fields.insert(1, unit);
                }
            }
        }
        self.ghost.clear();
        self.outcome = self.nodes().map(|(nodes, say)| {
            self.show(&nodes);
            say
        });
    }
    fn number(&self, label: &str, from: f64, to: f64) -> Result<f64, String> {
        let text = self.value(label);
        if text.is_empty() {
            return Ok(0.);
        }
        text.parse().ok().filter(|v| (from..=to).contains(v)).ok_or_else(|| format!("{label} is a number from {from} to {to}"))
    }
    /// The items as the symbol or footprint gets them, and what they are in words.
    pub(super) fn nodes(&self) -> Result<(Vec<Sexpr>, String), String> {
        let drawing = match &self.drawing {
            Some(d) => d.as_ref().map_err(Clone::clone)?,
            None if self.of.0.is_empty() => return Err("Choose a file, or type its name".into()),
            None => return Err("There is no such file".into()),
        };
        let area = drawing.area(|_| true).ok_or("The file has no drawing in it")?;
        let wide = self.number(WIDE, 0., 1000.)?;
        let scale = match wide {
            0. => self.value(SCALE).parse().ok().filter(|v: &f64| v.is_finite() && *v > 0.).ok_or("The scale is a number above 0")?,
            _ if area[2] > area[0] => wide / (area[2] - area[0]),
            _ => return Err("It cannot be made that wide".into()),
        };
        let origin = if self.value(HOLD) == HOLDS[0] { [(area[0] + area[2]) / 2., (area[1] + area[3]) / 2.] } else { [0.; 2] };
        let place = [self.number("X", -500., 500.)?, self.number("Y", -500., 500.)?];
        let layer = self.value(LAYER).to_owned();
        let made = drawing.items(&Manner {
            board: !self.symbols,
            scale,
            origin,
            width: self.number(WIDTH, 0., 100.)?,
            layer: &|_| Some(layer.clone()),
            gap: self.number(GAP, 0., 100.)?,
            group: None,
        })?;
        if made.items.is_empty() {
            return Err("At this scale nothing is left of it".into());
        }
        let long = |v: f64| (v * scale * 1e3).round() / 1e3;
        let n = made.items.len();
        let mut say = format!("{n} item{}, {} × {} mm", if n == 1 { "" } else { "s" }, long(area[2] - area[0]), long(area[3] - area[1]));
        if made.closed > 0 {
            say.push_str(&format!(". {} gaps closed", made.closed));
        }
        if !drawing.left_out.is_empty() {
            let what: Vec<String> = drawing.left_out.iter().map(|(k, n)| format!("{n} {k}")).collect();
            say.push_str(&format!(". Left out: {}", what.join(", ")));
        }
        Ok((made.items.into_iter().map(|n| own(n, self.symbols, place)).collect(), say))
    }
    fn show(&mut self, nodes: &[Sexpr]) {
        const INK: u32 = 0x4fd1c5d0;
        let mut pen = Pen { items: vec![], y: if self.symbols { -1. } else { 1. } };
        for n in nodes {
            if matches!(n.key(), "text" | "fp_text") {
                let (h, justify, _) = effects(n);
                let at = n.xy("at").map(|p| pen.flip(p)).unwrap_or_default();
                let turn = n.get("at").and_then(|a| a.num(2)).unwrap_or(0.) / if self.symbols { 10. } else { 1. };
                let justify: Vec<&str> = justify.iter().map(String::as_str).collect();
                pen.text(0, INK, at, &n.arg(usize::from(!self.symbols)), h, turn, &justify);
                continue;
            }
            let kind = n.get("fill").map(|f| f.get("type").map_or_else(|| f.arg(0), |t| t.arg(0))).unwrap_or_default();
            let fill = (!matches!(kind.as_str(), "" | "no" | "none")).then_some(INK & 0xffffff00 | 0x60);
            pen.graphic(0, n, INK, fill, stroke_width(n).unwrap_or(0.).max(0.));
        }
        if nodes.len() > SHOWN {
            let [x, y, r, b] = Scene::new(std::mem::take(&mut pen.items)).bounds();
            pen.push(0, INK, Shape::Polygon([[x, y], [r, y], [r, b], [x, b]].into(), 0.05));
        }
        self.ghost = pen.items;
    }
}

/// Puts the drawing where KiCad writes one: before pads and pins and what follows them.
fn insert(cell: &mut Sexpr, outer: usize, nodes: Vec<Sexpr>) -> BTreeSet<u64> {
    let last = ["pin", "pad", "zone", "group", "embedded_fonts", "embedded_files", "model"];
    let all = parent(cell, outer).items_mut();
    let at = all.iter().position(|n| last.contains(&n.key())).unwrap_or(all.len());
    let made = (at..at + nodes.len()).map(|i| id(outer, i)).collect();
    all.splice(at..at, nodes);
    made
}

impl LibraryEditor {
    pub fn open_import(&mut self, cx: &mut Context<Self>) {
        self.commit_field(cx);
        self.cancel();
        if self.cell().is_none() {
            self.message = Some("Open a symbol first".into());
        } else if self.cell().is_some_and(|c| c.get("extends").is_some()) {
            self.message = Some("A derived symbol has no drawing of its own".into());
        } else {
            self.import = Some(Import::new(self.doc.symbols, self.layer));
            self.begin(Target::Import(0), FILE);
        }
        self.sync(cx);
    }
    /// Asks for the file. Without a file chooser its name is typed in.
    pub(super) fn ask_drawing(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(import) = &mut this.import {
                    this.editing = None;
                    import.set(0, &path.display().to_string());
                    this.sync(cx);
                }
            });
        }).detach();
    }
    pub(super) fn make_import(&mut self, cx: &mut Context<Self>) {
        self.commit_field(cx);
        let Some(import) = &self.import else { return };
        let (nodes, say) = match import.nodes() {
            Ok(made) => made,
            // The form says why.
            Err(_) => return self.sync(cx),
        };
        let (kind, unit) = (&*self.kind, self.unit);
        let made = self.doc.edit(kind, self.current, |cell| {
            let outer = kind.holder(cell, unit);
            Ok(insert(cell, outer, nodes))
        });
        if let Some(made) = self.attempt(cx, made) {
            self.import = None;
            self.selected = made;
            self.message = Some(format!("Imported {say}"));
            self.fit(cx);
        }
    }
    pub(super) fn render_import(&self, import: &Import, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let rows: Vec<_> = import.rows().iter().enumerate().map(|(i, f)| self.render_field(1100 + i, Target::Import(i), f.clone(), cx)).collect();
        let (color, say) = match &import.outcome {
            Ok(say) => (t.dim(), say.clone()),
            Err(why) => (t.warn(), why.clone()),
        };
        div()
            .absolute()
            .top_2()
            .left_2()
            .w(px(340.))
            .occlude()
            .bg(t.raise())
            .border_1()
            .border_color(t.rule())
            .child(div().px_2().py_1().text_color(t.dim()).child("Import graphics (DXF or SVG), in millimetres"))
            .children(rows)
            .child(div().px_2().py_1().text_color(color).child(say))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .p_1()
                    .child(self.text_button("import-file", Icon::Open, "Choose file").on_click(cx.listener(|this, _, _, cx| this.ask_drawing(cx))))
                    .child(self.text_button("import-cancel", Icon::Close, "Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.cancel();
                        this.sync(cx);
                    })))
                    .child(self.text_button("import-make", Icon::Check, "Import").on_click(cx.listener(|this, _, _, cx| this.make_import(cx)))),
            )
    }
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;
