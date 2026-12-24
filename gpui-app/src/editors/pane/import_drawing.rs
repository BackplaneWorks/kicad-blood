//! Import Graphics: a DXF or SVG file as drawings of a board or a sheet, held by the cursor or
//! put at a point.
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, quote};
use crate::engine::drawing_import::{Drawing, Made, Manner};
use board_setup::TextBox;
use std::sync::Arc;

#[path = "import_preview.rs"]
mod preview;

const FILE: &str = "File (DXF or SVG)";
const UNIT: &str = "Its unit (it names none)";
const SCALE: &str = "Scale";
const WIDE: &str = "Or this wide";
const HOW: &str = "Layers";
const LAYER: &str = "On layer";
const WIDTH: &str = "Line width";
const GAP: &str = "Close gaps up to";
const GROUP: &str = "Group them";
const PLACE: &str = "Place it";
const FROM: &str = "Counted from";
const UNITS: [(&str, f64); 5] = [("millimetres", 1.), ("inches", 25.4), ("mils", 0.0254), ("centimetres", 10.), ("feet", 304.8)];
/// More of the file's layers than this are not listed one by one.
const ROWS: usize = 60;

/// What the form knows about the file.
#[derive(Default)]
pub(in super::super) struct Brought {
    board: bool,
    layers: Vec<String>,
    /// The file and the unit that `drawing` is of.
    of: (String, f64),
    drawing: Option<Result<Arc<Drawing>, String>>,
    preview: preview::Cache,
    layer_table: Option<Sexpr>,
    outcome: Option<Result<String, String>>,
}

/// The board's layer for one of the file's, by KiCad's names for it.
fn like(name: &str, layers: &[String]) -> Option<usize> {
    const OTHER: [(&str, &str); 14] = [
        ("F.Adhesive", "F.Adhes"),
        ("B.Adhesive", "B.Adhes"),
        ("F.Silkscreen", "F.SilkS"),
        ("B.Silkscreen", "B.SilkS"),
        ("F.Courtyard", "F.CrtYd"),
        ("B.Courtyard", "B.CrtYd"),
        ("User.Drawings", "Dwgs.User"),
        ("User.Comments", "Cmts.User"),
        ("User.Eco1", "Eco1.User"),
        ("User.Eco2", "Eco2.User"),
        ("F.Solder Mask", "F.Mask"),
        ("B.Solder Mask", "B.Mask"),
        ("F.Solder Paste", "F.Paste"),
        ("B.Solder Paste", "B.Paste"),
    ];
    let own = OTHER.iter().find(|o| o.0.eq_ignore_ascii_case(name)).map_or(name, |o| o.1);
    layers.iter().position(|l| l.eq_ignore_ascii_case(own))
}
fn row(layer: &str) -> String {
    format!("Its layer {layer}")
}
/// A path as a person types or pastes it.
fn plain(text: &str) -> String {
    let text = text.trim().trim_matches(['"', '\'']);
    let text = text.strip_prefix("file://").unwrap_or(text);
    match (text.strip_prefix("~/"), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).display().to_string(),
        _ => text.to_owned(),
    }
}

impl Form {
    pub(super) fn lay_out_import(&mut self, layers: Vec<String>, board: bool, now: &str) {
        self.brought = Brought { board, layers, ..Brought::default() };
        self.head("What to bring in");
        self.text(FILE, "");
        self.text(SCALE, "1");
        self.text(WIDE, "");
        self.text(WIDTH, if board { "0.1" } else { "0" });
        self.text(GAP, "");
        self.head("Where to put it");
        if board {
            self.one(HOW, "all on one layer", ["the file's layers as chosen below".into()]);
            let all = self.brought.layers.clone();
            if let Some(first) = all.first() {
                self.one(LAYER, first, all[1..].iter().cloned());
                self.when(HOW, 0);
                // A drawing on copper is seldom meant.
                let own = |name: &str| all.iter().position(|l| l == name);
                let at = own(now).filter(|_| !now.ends_with(".Cu")).or_else(|| own("Dwgs.User")).unwrap_or(0);
                self.active = self.fields.len() - 1;
                self.pick(at);
            }
        }
        self.one(PLACE, "with the mouse", ["at this point".into()]);
        for name in ["X", "Y"] {
            self.text(name, "0");
            self.when(PLACE, 1);
        }
        let mut origins = self.ground.origins.iter().map(|o| o.0.clone());
        if let Some(first) = origins.next() {
            let rest: Vec<_> = origins.collect();
            self.one(FROM, &first, rest);
            self.when(PLACE, 1);
        }
        if board {
            self.tick(GROUP, false);
        }
        self.active = 1;
        self.settle();
    }
    pub(super) fn take_file(&mut self, path: &std::path::Path) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.name == FILE) {
            f.value = Value::Text(TextBox::line(path.display().to_string()));
        }
        self.settle();
    }
    /// Reads the file when it or its unit is another one than before.
    pub(super) fn settle_import(&mut self) {
        let file = plain(self.typed(FILE).unwrap_or_default());
        let other = file != self.brought.of.0;
        // The unit that was chosen is for the file before.
        let of = (file, if other { 1. } else { UNITS[self.index(UNIT)].1 });
        if of != self.brought.of {
            let path = PathBuf::from(&of.0);
            // Half a name while it is typed is no file yet.
            self.brought.drawing = path.is_file().then(|| Drawing::open(&path, of.1).map(Arc::new));
            self.brought.of = of;
            if other {
                self.list_file();
            }
        }
        self.brought.preview = preview::Cache::default();
        self.brought.outcome = Some(self.import_outcome());
    }
    /// The rows that depend on the file.
    fn list_file(&mut self) {
        let active = self.fields.get(self.active).map(|f| f.name.clone()).unwrap_or_default();
        self.fields.retain(|f| f.name != UNIT && !f.name.starts_with("Its layer "));
        let (mut unit, mut rows) = (None, vec![]);
        if let Some(Ok(d)) = &self.brought.drawing {
            if d.dxf && !d.sized {
                let names = UNITS.map(|u| u.0.to_owned()).to_vec();
                unit = Some(Field::new(UNIT, Value::One(names, 0)));
            }
            if self.brought.board && d.dxf {
                let all: Vec<String> = ["leave out".to_owned()].into_iter().chain(self.brought.layers.iter().cloned()).collect();
                rows = d.layers().iter().take(ROWS).map(|l| {
                    let at = like(l, &self.brought.layers).map_or(0, |i| i + 1);
                    Field { when: Some((HOW, 1)), ..Field::new(row(l), Value::One(all.clone(), at)) }
                }).collect();
            }
        }
        if let Some(i) = self.fields.iter().position(|f| f.name == FILE) {
            self.fields.splice(i + 1..i + 1, unit);
        }
        if let Some(i) = self.fields.iter().position(|f| f.name == LAYER) {
            self.fields.splice(i + 1..i + 1, rows);
        }
        self.active = self.fields.iter().position(|f| f.name == active).unwrap_or(1);
    }
    fn drawing(&self) -> Result<&Drawing, String> {
        match &self.brought.drawing {
            Some(d) => d.as_deref().map_err(Clone::clone),
            None if self.brought.of.0.is_empty() => Err("Choose a file, or type its name".into()),
            None => Err("There is no such file".into()),
        }
    }
    /// The board's layer for a layer of the file.
    fn goes_to(&self, layer: &str) -> Option<String> {
        if !self.brought.board {
            return Some(String::new());
        }
        if self.index(HOW) == 0 {
            return self.brought.layers.get(self.index(LAYER)).cloned();
        }
        let name = row(layer);
        self.chosen(&name).map(str::to_owned)
    }
    fn scale(&self, area: [f64; 4]) -> Result<f64, String> {
        let wide = self.typed(WIDE)?;
        if !wide.is_empty() {
            let (is, to) = (area[2] - area[0], self.long(WIDE)?);
            return if is > 0. && to > 0. { Ok(to / is) } else { Err("It cannot be made that wide".into()) };
        }
        let text = self.typed(SCALE)?;
        text.parse::<f64>().ok().filter(|v| v.is_finite() && *v > 0.).ok_or_else(|| "The scale is a number above 0".into())
    }
    fn size(&self, name: &str) -> Result<f64, String> {
        if self.typed(name)?.is_empty() {
            return Ok(0.);
        }
        self.long(name).and_then(|v| if (0. ..=100.).contains(&v) { Ok(v) } else { Err(format!("{name} goes from 0 to 100 mm")) })
    }
    /// The area of the file that comes in, and by how much it is enlarged.
    fn import_size(&self) -> Result<([f64; 4], f64), String> {
        let area = self.drawing()?.area(|l| self.goes_to(l).is_some()).ok_or("Choose a layer for something in the file")?;
        Ok((area, self.scale(area)?))
    }
    fn import_outcome(&self) -> Result<String, String> {
        let drawing = self.drawing()?;
        let (area, scale) = self.import_size()?;
        self.size(WIDTH)?;
        self.size(GAP)?;
        self.import_place()?;
        let n = drawing.pieces.iter().filter(|p| self.goes_to(&p.layer).is_some()).count();
        let long = |v: f64| mm((v * scale * 1e3).round() / 1e3);
        let mut say = format!("{}, {} × {}", counted(n, "item"), long(area[2] - area[0]), long(area[3] - area[1]));
        if !drawing.left_out.is_empty() {
            let what: Vec<String> = drawing.left_out.iter().map(|(k, n)| format!("{n} {k}")).collect();
            say.push_str(&format!(". Left out: {}", what.join(", ")));
        }
        Ok(say)
    }
    /// The point it goes to, unless the mouse says.
    fn import_place(&self) -> Result<Option<XY>, String> {
        if self.index(PLACE) == 0 {
            return Ok(None);
        }
        let from = self.ground.origins.get(self.index(FROM)).map_or([0.; 2], |o| o.1);
        Ok(Some([from[0] + self.long("X")?, from[1] + self.long("Y")?]))
    }
    fn imported(&self) -> Result<(Made, Option<XY>), String> {
        let (area, scale) = self.import_size()?;
        let place = self.import_place()?;
        // With the mouse it hangs by its own origin when that is on it, else by its middle.
        let [x, y, r, b] = area;
        let on = x <= 0. && r >= 0. && y <= 0. && b >= 0.;
        let origin = if place.is_some() || on { [0.; 2] } else { [(x + r) / 2., (y + b) / 2.] };
        let name = PathBuf::from(&self.brought.of.0).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let made = self.drawing()?.items(&Manner {
            board: self.brought.board,
            scale,
            origin,
            width: self.size(WIDTH)?,
            layer: &|l| self.goes_to(l),
            gap: self.size(GAP)?,
            group: self.is(GROUP).then_some(name.as_str()),
        })?;
        if made.items.is_empty() {
            return Err("At this scale nothing is left of it".into());
        }
        Ok((made, place))
    }
    pub(super) fn import_said(&self) -> Option<Result<String, String>> {
        self.brought.outcome.clone()
    }
}

fn clipboard(items: Vec<Sexpr>, board: Option<(&str, Sexpr)>) -> String {
    if let Some((version, layers)) = board {
        let head = [list("version", [atom(version)]), list("generator", [quote("kicad-blood")]), layers];
        list("kicad_pcb", head.into_iter().chain(items)).to_file()
    } else {
        [list("lib_symbols", [])].iter().chain(&items).map(Sexpr::to_file).collect()
    }
}

impl KicadBloodPane {
    pub(super) fn open_import(&mut self) -> Result<(), String> {
        let board = match self.mode() {
            EditorMode::Pcb => true,
            EditorMode::Schematic => false,
            _ => return Err("Drawings can be imported on a board or a schematic".into()),
        };
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let mut layers: Vec<_> = sheet.layers.iter().collect();
        layers.sort_by_key(|l| (!l.copper, l.copper && l.name == BACK, l.copper && l.name != FRONT));
        let layers = layers.into_iter().map(|l| l.name.clone()).collect();
        let mut origins = vec![("the page's corner".to_owned(), [0.; 2])];
        if board {
            let setup = sheet.doc.section("setup")?;
            for (key, name) in [("aux_axis_origin", "the drill origin"), ("grid_origin", "the grid origin")] {
                origins.push((name.into(), setup.xy(key).unwrap_or_default()));
            }
        }
        origins.push(("the origin set with Space".into(), sheet.view.origin));
        let ground = arrange::Ground { origins, ..Default::default() };
        let now = sheet.tools.layer.clone();
        let mut form = Form { ground, ..Form::new(Kind::Import, sheet.doc.path().to_owned(), sheet.doc.revision()) };
        form.lay_out_import(layers, board, &now);
        if board { form.brought.layer_table = sheet.doc.section("layers").ok(); }
        self.bulk = Some(form);
        Ok(())
    }
    /// Asks for the file. Without a file chooser its name is typed in.
    pub(in super::super) fn ask_drawing(&mut self, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Import".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(form) = this.bulk.as_mut().filter(|f| f.kind == Kind::Import) {
                    form.take_file(&path);
                    cx.notify();
                }
            });
        }).detach();
    }
    pub(super) fn apply_import(&mut self) -> Result<(), String> {
        let Some(form) = self.bulk.as_ref() else { return Ok(()) };
        let what = form.import_outcome()?;
        let (board, path) = (form.brought.board, form.path.clone());
        let (made, place) = form.imported()?;
        let sheet = self.sheet()?;
        if sheet.doc.path() != path {
            return Err("Another file is open now. Close this and open it again".into());
        }
        let text = if board {
            let file = sheet.doc.text()?;
            let number = file.split_once("(version ").and_then(|(_, t)| t.split_once(')')).ok_or("The board has no version")?.0;
            clipboard(made.items, Some((number.trim(), sheet.doc.section("layers")?)))
        } else {
            clipboard(made.items, None)
        };
        let mut say = what;
        if made.closed > 0 {
            say.push_str(&format!(". Closed {}", counted(made.closed, "gap")));
        }
        if made.loose > 0 {
            say.push_str(&format!(". {}", counted(made.loose, "loose end")));
        }
        match place {
            Some(to) => {
                self.apply(&[Edit::Paste { text, from: [0.; 2], to, numbers: None }])?;
                self.message = Some(format!("Imported {say}"));
            }
            None => {
                let clip = crate::engine::glimpse(&text, board)?;
                self.sheet()?.tools.hold(text, clip.shapes, [0.; 2]);
                self.message = Some(format!("Click to place it: {say}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "import_drawing_tests.rs"]
mod tests;
