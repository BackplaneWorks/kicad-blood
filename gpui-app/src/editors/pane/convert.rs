//! Create from Selection: the form for `engine/convert.rs`, with KiCad's conversion settings.
use super::*;
use crate::editors::tools::{Form as Into, ZoneSpec};

const INTO: &str = "Create";
const HOW: &str = "Shape";
const GAP: &str = "Gap";
const WIDTH: &str = "Line width";
const DELETE: &str = "Delete the originals";
const HULL: usize = 2;

#[derive(Default)]
pub(super) struct Converts {
    ids: Vec<u64>,
    layer: String,
    /// What is drawn on this layer has this line width where nothing else is said.
    usual: f64,
    /// The settings of a new zone.
    zone: ZoneSpec,
    /// Letters of footprints.
    inside: usize,
}

impl Form {
    fn lay_out_convert(&mut self, kept: &[(String, String)]) {
        self.head("What to create");
        self.one(INTO, "polygon", ["zone", "rule area"].map(String::from));
        self.one(HOW, "along the centre lines, filled", ["along the centre lines, as wide as the first line", "bounding hull around everything"].map(String::from));
        self.text(GAP, "0 mm");
        self.when(HOW, HULL);
        self.text(WIDTH, "0 mm");
        self.when(HOW, HULL);
        self.head("Afterwards");
        self.tick(DELETE, true);
        self.set_again(kept);
        self.active = self.fields.iter().position(|f| f.name == INTO).unwrap_or(0);
    }
    pub(super) fn convert_edit(&self) -> Result<(Edit, String), String> {
        let c = &self.convert;
        let (what, hull) = (self.index(INTO), self.index(HOW) == HULL);
        let (mut around, mut width) = (None, None);
        if hull {
            let gap = self.long(GAP)?;
            around = Some(gap);
            if what == 0 {
                let own = self.long(WIDTH)?;
                if !(0. ..=1000.).contains(&own) {
                    return Err("The line width goes from 0 to 1000 mm".into());
                }
                let wide = if own == 0. { c.usual } else { own };
                width = Some(wide);
                // The line lies outside of the gap, as in KiCad.
                around = Some(if gap > 0. { gap + wide / 2. } else { gap });
            }
        }
        let to = match what {
            0 => Into::Polygon { line: self.index(HOW) > 0, width },
            1 => Into::Zone { spec: ZoneSpec { keepout: None, ..c.zone.clone() } },
            _ => Into::Zone { spec: ZoneSpec { keepout: Some(c.zone.keepout.clone().unwrap_or_default()), ..c.zone.clone() } },
        };
        let gone = self.is(DELETE);
        let name = ["Polygons", "Zones", "Rule areas"][what.min(2)];
        let mut said = format!("{name} on {} from {}", c.layer, counted(c.ids.len(), "item"));
        if gone && c.inside < c.ids.len() {
            said += if c.ids.len() - c.inside == 1 { ". The original goes" } else { ". The originals go" };
        }
        if gone && c.inside > 0 {
            said += ". Texts of footprints go too, but their reference and value are only hidden";
        }
        Ok((Edit::Convert { ids: c.ids.clone(), to, layer: c.layer.clone(), keep: !gone, around }, said))
    }
}

impl KicadBloodPane {
    pub(super) fn open_convert(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let kept = self.convert_kept.clone();
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        if ids.is_empty() {
            return Err("Select drawings, texts, barcodes, zones or tracks first".into());
        }
        let mut inside = 0;
        for id in &ids {
            // Letters on the board itself are drawings, those of a footprint are not.
            inside += usize::from(sheet.doc.kind(*id)?.0 == "text" && sheet.doc.outset_sources(*id)?.is_empty());
        }
        let (layer, zone) = (sheet.tools.layer.clone(), sheet.tools.zone.clone());
        let path = sheet.doc.path().to_owned();
        let project = std::fs::read(path.with_extension("kicad_pro")).unwrap_or_default();
        let project: serde_json::Value = serde_json::from_slice(&project).unwrap_or_default();
        let usual = outset::usual(&project["board"]["design_settings"]["defaults"], &layer);
        let mut form = Form { convert: Converts { ids, layer, usual, zone, inside }, ..Form::new(Kind::Convert, path, sheet.doc.revision()) };
        form.lay_out_convert(&kept);
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    /// Whether what was made went into a footprint, which is selected then.
    pub(in crate::editors) fn holds_a_part(&mut self) -> bool {
        let Ok(sheet) = self.sheet() else { return false };
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        matches!(ids[..], [id] if sheet.doc.kind(id).is_ok_and(|k| k.0 == "footprint"))
    }
    /// How it reads once it is done. The settings come back the next time.
    pub(super) fn convert_done(&mut self, said: &str) -> String {
        self.convert_kept = self.bulk.as_ref().map(Form::settings).unwrap_or_default();
        let said = if self.holds_a_part() { said.replacen(" from ", ", in the footprint, from ", 1) } else { said.to_owned() };
        said.replace("Texts of footprints go too", "Texts of footprints went too").replace("The originals go", "The originals are gone").replace("The original goes", "The original is gone")
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn the_form_has_the_gap_beyond_the_line() {
        let mut f = Form { convert: Converts { ids: vec![1, 2], layer: "F.SilkS".into(), usual: 0.12, zone: ZoneSpec::default(), inside: 0 }, ..blank(Kind::Convert) };
        f.lay_out_convert(&[]);
        let told = |f: &Form| {
            let Edit::Convert { to, around, keep, .. } = f.convert_edit().unwrap().0 else { panic!() };
            (to, around, keep)
        };
        assert_eq!(told(&f), (Into::Polygon { line: false, width: None }, None, false));
        assert_eq!(f.convert_edit().unwrap().1, "Polygons on F.SilkS from 2 items. The originals go");
        set(&mut f, HOW, "bounding hull around everything");
        assert_eq!(told(&f), (Into::Polygon { line: true, width: Some(0.12) }, Some(0.), false));
        set(&mut f, GAP, "0.2 mm");
        set(&mut f, WIDTH, "0.2 mm");
        assert!((told(&f).1.unwrap() - 0.3).abs() < 1e-9);
        set(&mut f, GAP, "-0.2 mm");
        assert_eq!(told(&f).1, Some(-0.2));
        // A zone has no line.
        set(&mut f, GAP, "0.2 mm");
        set(&mut f, INTO, "zone");
        set(&mut f, DELETE, "no");
        assert_eq!((told(&f).1, told(&f).2), (Some(0.2), true));
        let kept = f.settings();
        let mut g = Form { ..blank(Kind::Convert) };
        g.lay_out_convert(&kept);
        assert_eq!(g.settings(), kept);
        set(&mut f, INTO, "polygon");
        set(&mut f, WIDTH, "-1");
        assert!(f.convert_edit().is_err());
    }
}
