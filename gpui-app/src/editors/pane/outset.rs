//! Outset Items: the form for `engine/outset.rs`.
use super::*;
use crate::engine::outset::{How, Source, outset};

const PADS: &str = "Pads";
const BY: &str = "Distance around";
const ROUND: &str = "Round corners";
const LAYER: &str = "Layer";
const LINE: &str = "Line width";
const OWN: &str = "as the original";
const USUAL: &str = "as Board Setup has it for the layer";
const TYPED: &str = "as typed here";
const WIDTH: &str = "Width";
const SNAP: &str = "Rectangles grow out to a grid";
const GRID: &str = "Grid";
const DELETE: &str = "Delete the original drawings";

struct Thing {
    id: u64,
    number: String,
    locked: bool,
    source: Source,
}
#[derive(Default)]
pub(super) struct Outsets {
    things: Vec<Thing>,
    /// By layer, from Board Setup.
    defaults: serde_json::Value,
    edit: Option<Edit>,
}

/// As `KiCad` has it where the board says nothing.
pub(super) fn usual(defaults: &serde_json::Value, layer: &str) -> f64 {
    let class = crate::editors::text_style::class_of(layer);
    let plain = match class {
        "silk" | "fab" | "other" => 0.1,
        "copper" => 0.2,
        _ => 0.05,
    };
    defaults[format!("{class}_line_width")].as_f64().filter(|w| *w > 0.).unwrap_or(plain)
}

impl Form {
    /// What was last drawn with it, but for the pads.
    fn keep_outset(&self) -> Vec<(String, String)> {
        let mut all = self.settings();
        all.retain(|f| f.0 != PADS);
        all
    }
    /// What every row says, by its name.
    pub(super) fn settings(&self) -> Vec<(String, String)> {
        let said = |f: &Field| match &f.value {
            Value::Tick(on) => on.to_string(),
            Value::One(all, i) => all[*i].clone(),
            Value::Text(t) => t.text.clone(),
            Value::Head => String::new(),
        };
        self.fields.iter().filter(|f| !matches!(f.value, Value::Head)).map(|f| (f.name.clone(), said(f))).collect()
    }
    fn lay_out_outset(&mut self, layers: &[String], numbers: Vec<String>, number: Option<&str>, kept: &[(String, String)]) {
        self.head("What to draw");
        if !numbers.is_empty() {
            let at = number.and_then(|n| numbers.iter().position(|m| m == n)).map_or(0, |i| i + 1);
            self.one(PADS, "all of the footprint", numbers);
            if let Some(Field { value: Value::One(_, now), .. }) = self.fields.last_mut() {
                *now = at;
            }
        }
        // As KiCad has it at first on a board.
        self.text(BY, "1 mm");
        self.tick(ROUND, true);
        self.one(LAYER, OWN, layers.iter().cloned());
        self.one(LINE, OWN, [USUAL, TYPED].map(String::from));
        self.text(WIDTH, "0.1 mm");
        self.when(LINE, 2);
        self.tick(SNAP, false);
        self.text(GRID, "0.01 mm");
        self.head("Afterwards");
        self.tick(DELETE, false);
        self.set_again(kept);
        self.active = self.fields.iter().position(|f| f.name == BY).unwrap_or(0);
    }
    /// The rows as `settings` had them.
    pub(super) fn set_again(&mut self, kept: &[(String, String)]) {
        for f in &mut self.fields {
            let Some((_, was)) = kept.iter().find(|k| k.0 == f.name) else { continue };
            match &mut f.value {
                Value::Tick(on) => *on = was == "true",
                Value::One(all, i) => *i = all.iter().position(|a| a == was).unwrap_or(0),
                Value::Text(t) => *t = TextBox::line(was.clone()),
                Value::Head => {}
            }
        }
    }
    /// What it draws, in words. Keeps the edit that does it.
    pub(super) fn outset_outcome(&mut self) -> Result<String, String> {
        self.outset.edit = None;
        let width = match self.index(LINE) {
            2 => Some(self.long(WIDTH)?),
            _ => None,
        };
        let layer = self.chosen(LAYER);
        let grid = if self.is(SNAP) { Some(self.long(GRID)?) } else { None };
        let defaults = &self.outset.defaults;
        let own = self.index(LINE) == 0;
        let how = How { by: self.long(BY)?, round: self.is(ROUND), layer, width, grid, usual: &|l| usual(defaults, l) };
        how.check()?;
        let number = self.chosen(PADS);
        let (mut made, mut gone, mut locked, mut left, mut around) = (vec![], vec![], 0, 0, 0);
        let (mut pads, mut ids) = (0, BTreeSet::new());
        for t in &self.outset.things {
            let pad = matches!(t.source, Source::Pad(_));
            if pad && number.is_some_and(|n| n != t.number) {
                continue;
            }
            pads += usize::from(pad);
            let mut new = outset(&t.source, &how, "gr_");
            if new.is_empty() {
                left += 1;
                continue;
            }
            if !own && width.is_none() {
                // The layer's own width even where the original has one.
                for n in &mut new {
                    let to = usual(defaults, &n.get("layer").map(|l| l.arg(0)).unwrap_or_default());
                    if let Some(w) = n.get_mut("stroke").and_then(|s| s.get_mut("width")) {
                        *w = crate::editors::sexpr::list("width", [crate::editors::sexpr::num(to)]);
                    }
                }
            }
            around += 1;
            ids.insert(t.id);
            made.extend(new.iter().map(crate::editors::sexpr::Sexpr::compact));
            if !pad && self.is(DELETE) {
                if t.locked { locked += 1 } else { gone.push(t.id) }
            }
        }
        if made.is_empty() {
            return Err(if how.by <= 0. { "Nothing would be left inside" } else { "None of these can have an outset. Lines, arcs, rectangles, circles and pads can, but for slanted, cut or drawn pads" }.into());
        }
        let what = if pads == self.outset.things.len() { "pad" } else { "item" };
        let mut said = format!("Draws {} around {}", counted(made.len(), "new item"), counted(around, what));
        if !gone.is_empty() {
            said += &format!(" and deletes {}", counted(gone.len(), "original"));
        }
        if left > 0 {
            said += &format!(". {left} cannot have one");
        }
        if locked > 0 {
            said += &format!(". {} {}", counted(locked, "locked original"), if locked == 1 { "stays" } else { "stay" });
        }
        self.outset.edit = Some(Edit::Outset { ids: ids.into_iter().collect(), made, gone });
        Ok(said)
    }
    pub(super) fn outset_edit(&self) -> Result<(Edit, String), String> {
        let said = self.outcome()?;
        Ok((self.outset.edit.clone().ok_or("There is nothing to draw")?, said))
    }
}

impl KicadBloodPane {
    /// For what is selected, or else the pad under the pointer.
    pub(super) fn open_outset(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let kept = self.outset_kept.clone();
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let mut ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let mut pointed = None;
        if ids.is_empty() && let Some(at) = sheet.view.cursor {
            let layer = sheet.tools.layer.clone();
            pointed = sheet.doc.pad_at(at, 3. / sheet.view.px_per_mm(), &layer)?;
            ids.extend(pointed.map(|p| p.0));
        }
        if ids.is_empty() {
            return Err("Select drawings or footprints, or point at a pad".into());
        }
        let (mut things, mut parts, mut number) = (vec![], 0, None);
        for id in ids {
            let part = sheet.doc.owner(id)?;
            let locked = sheet.doc.kind(id)?.1;
            let own = sheet.doc.outset_sources(id)?;
            parts += usize::from(own.first().is_some_and(|s| matches!(s.1, Source::Pad(_))));
            number = number.or(pointed.and_then(|p| own.get(p.1)).map(|s| s.0.clone()));
            things.extend(own.into_iter().map(|(number, source)| Thing { id: part, number, locked, source }));
        }
        if things.is_empty() {
            return Err("Select drawn lines, arcs, rectangles, circles or footprints with pads first".into());
        }
        let mut numbers: Vec<String> = vec![];
        if parts == 1 {
            for t in &things {
                if !t.number.is_empty() && !numbers.contains(&t.number) {
                    numbers.push(t.number.clone());
                }
            }
        }
        let mut layers: Vec<_> = sheet.layers.iter().collect();
        layers.sort_by_key(|l| (l.copper, l.copper && l.name == BACK, l.copper && l.name != FRONT));
        let layers: Vec<String> = layers.into_iter().map(|l| l.name.clone()).collect();
        let path = sheet.doc.path().to_owned();
        let project = std::fs::read(path.with_extension("kicad_pro")).unwrap_or_default();
        let project: serde_json::Value = serde_json::from_slice(&project).unwrap_or_default();
        let defaults = project["board"]["design_settings"]["defaults"].clone();
        let mut form = Form { outset: Outsets { things, defaults, edit: None }, ..Form::new(Kind::Outset, path, sheet.doc.revision()) };
        form.lay_out_outset(&layers, numbers, number.as_deref(), &kept);
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    /// How it reads once it is done. The settings come back the next time.
    pub(super) fn outset_done(&mut self, said: &str) -> String {
        self.outset_kept = self.bulk.as_ref().map(Form::keep_outset).unwrap_or_default();
        said.replacen("Draws", "Drew", 1).replacen("deletes", "deleted", 1)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::*;
    use core::prelude::v1::test;
    fn form(texts: &[(&str, &str, bool)]) -> Form {
        let thing = |(i, t): (usize, &(&str, &str, bool))| {
            let n = crate::editors::sexpr::parse(t.1).unwrap();
            let source = if n.key() == "pad" { Source::Pad(crate::engine::pads::copper_in_library(&n)) } else { Source::Drawing(n) };
            Thing { id: i as u64, number: t.0.into(), locked: t.2, source }
        };
        let defaults = serde_json::json!({"silk_line_width": 0.15});
        Form { outset: Outsets { things: texts.iter().enumerate().map(thing).collect(), defaults, edit: None }, ..blank(Kind::Outset) }
    }
    #[test]
    fn the_form_says_what_it_draws_and_keeps_its_settings() {
        const LINE_: &str = "(gr_line (start 0 0) (end 5 0) (stroke (width 0.3) (type solid)) (layer \"F.Fab\"))";
        let pad = |n: &str| format!("(pad \"{n}\" smd rect (at 0 0) (size 1 2) (layers \"F.Cu\"))");
        let (a, b) = (pad("1"), pad("2"));
        let layers = ["F.SilkS", "F.CrtYd"].map(String::from);
        let mut f = form(&[("", LINE_, false), ("", LINE_, true), ("1", &a, false), ("2", &b, false)]);
        f.lay_out_outset(&layers, vec!["1".into(), "2".into()], Some("2"), &[]);
        // Of the pads only the one pointed at.
        assert_eq!(f.outset_outcome().unwrap(), "Draws 16 new items around 3 items");
        set(&mut f, DELETE, "yes");
        set(&mut f, ROUND, "no");
        set(&mut f, LAYER, "F.SilkS");
        set(&mut f, PADS, "all of the footprint");
        assert_eq!(f.outset_outcome().unwrap(), "Draws 4 new items around 4 items and deletes 1 original. 1 locked original stays");
        let widths = |f: &Form| {
            let Some(Edit::Outset { made, gone, ids }) = &f.outset.edit else { panic!() };
            assert_eq!((gone.as_slice(), ids.len()), (&[0][..], 4));
            made.iter().map(|m| crate::editors::sexpr::parse(m).unwrap()).map(|n| n.at(&["stroke", "width"]).unwrap().num(0).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(widths(&f), [0.3, 0.3, 0.15, 0.15]);
        set(&mut f, LINE, USUAL);
        f.outset_outcome().unwrap();
        assert_eq!(widths(&f), [0.15; 4]);
        set(&mut f, LINE, TYPED);
        set(&mut f, WIDTH, "0.2 mm");
        f.outset_outcome().unwrap();
        assert_eq!(widths(&f), [0.2; 4]);
        for wrong in ["0", "-1"] {
            set(&mut f, WIDTH, wrong);
            assert!(f.outset_outcome().is_err() && f.outset.edit.is_none());
        }
        set(&mut f, WIDTH, "0.2 mm");
        let kept = f.keep_outset();
        let mut g = form(&[("", LINE_, false)]);
        g.lay_out_outset(&layers, vec![], None, &kept);
        assert_eq!(g.keep_outset(), kept);
        set(&mut g, BY, "-1 mm");
        assert_eq!(g.outset_outcome().unwrap_err(), "Nothing would be left inside");
    }
}
