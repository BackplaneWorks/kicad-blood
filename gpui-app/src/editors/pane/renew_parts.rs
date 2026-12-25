//! Update Footprints from Library and Change Footprints, with KiCad's choices of what comes along.
use super::*;
use crate::engine::{FootprintPlan, Placed, Shelf, Taking};
use crate::review_focus::glob;

#[derive(Default)]
pub(super) struct Parts {
    shelf: Shelf,
    /// The footprint that they get, when it is another.
    to: Option<String>,
    held: BTreeSet<u64>,
}

const HELD: &str = "Selected now";
const PART: &str = "Of part (R1*)";
const VALUE: &str = "With value (10k*)";
const FROM: &str = "From library (Resistor_SMD:R*)";
const IN_PLACE: &str = "Keep pads where they are when the library moved or turned them";
const EXTRA: &str = "Remove texts that the library does not have";
const LAYERS: &str = "Layers of texts and which are shown";
const LOOKS: &str = "Sizes and styles of texts";
const PLACES: &str = "Places of texts";
const WORDS: &str = "Words of texts and fields";
const MARKS: &str = "Attributes: mounting, BOM, position files, do not populate";
const CLEAR: &str = "Clearances, mask, paste and zone connections";
const MODELS: &str = "3D models";
const SCALE: &str = "Reset scale";

fn few(names: &[&str]) -> String {
    match names.len() {
        0..=5 => names.join(", "),
        n => format!("{} and {} more", names[..4].join(", "), n - 4),
    }
}

/// What an update does, or why it does nothing.
fn told(plan: &FootprintPlan, another: bool) -> Result<String, String> {
    let left: String = plan.skipped.iter().map(|(why, parts)| format!(". {} left as is: {why}", few(&parts.iter().map(String::as_str).collect::<Vec<_>>()))).collect();
    if plan.parts == 0 {
        return Err("No footprint is meant".into());
    }
    if plan.lines.is_empty() {
        return Err(format!("Nothing to change: {} as in the library{left}", if plan.skipped.is_empty() { "the footprints meant are" } else { "the others are" }));
    }
    let mut what: BTreeMap<&str, usize> = BTreeMap::new();
    plan.lines.iter().flat_map(|l| &l.what).filter(|w| **w != "footprint").for_each(|w| *what.entry(w).or_default() += 1);
    let what: Vec<String> = what.into_iter().map(|(w, n)| format!("{w} {n}")).collect();
    let what = if what.is_empty() { String::new() } else { format!(" ({})", what.join(", ")) };
    let pads: Vec<&str> = plan.lines.iter().filter(|l| !another && l.pads != Default::default()).map(|l| l.reference.as_str()).collect();
    let pads = if pads.is_empty() { String::new() } else { format!(". Pads move, come or go on {}, and tracks may no longer meet them", few(&pads)) };
    Ok(format!("{} will change{what}{pads}{left}", counted(plan.lines.len(), "footprint")))
}

impl Form {
    fn lay_out_parts(&mut self) {
        let another = self.parts.to.is_some();
        self.head("Which footprints");
        if !self.parts.held.is_empty() {
            self.tick(HELD, true);
        }
        for name in [PART, VALUE, FROM] {
            self.text(name, "");
        }
        self.head("Take from the library, with the pads and the drawing");
        let u = Taking::usual(another);
        for (name, on) in [
            (WORDS, u.words), (LAYERS, u.layers), (LOOKS, u.looks), (PLACES, u.places), (EXTRA, u.extra),
            (MARKS, u.attributes), (CLEAR, u.clearances), (MODELS, u.models), (SCALE, u.scale), (IN_PLACE, u.in_place),
        ] {
            self.tick(name, on);
        }
        self.active = self.fields.iter().position(|f| !matches!(f.value, Value::Head)).unwrap_or(0);
    }
    fn taking(&self) -> Taking {
        Taking {
            in_place: self.is(IN_PLACE),
            extra: self.is(EXTRA),
            layers: self.is(LAYERS),
            looks: self.is(LOOKS),
            places: self.is(PLACES),
            words: self.is(WORDS),
            attributes: self.is(MARKS),
            clearances: self.is(CLEAR),
            models: self.is(MODELS),
            scale: self.is(SCALE),
        }
    }
    fn parts_plan(&self) -> Result<FootprintPlan, String> {
        let typed = |name: &str| self.typed(name).ok().filter(|p| !p.is_empty()).map(str::to_lowercase);
        let (part, value, from) = (typed(PART), typed(VALUE), typed(FROM));
        if self.parts.to.is_some() && !self.is(HELD) && part.is_none() && value.is_none() && from.is_none() {
            return Err("Choose which footprints change".into());
        }
        let like = |p: &Option<String>, text: String| p.as_ref().is_none_or(|p| glob(p, &text.to_lowercase()));
        let held = self.is(HELD);
        let meant = |p: &Placed| (!held || self.parts.held.contains(&p.id)) && like(&part, p.reference()) && like(&value, p.value()) && like(&from, p.footprint());
        Ok(self.parts.shelf.plan(&meant, &self.taking()))
    }
    pub(super) fn parts_outcome(&self) -> Result<String, String> {
        told(&self.parts_plan()?, self.parts.to.is_some())
    }
}

impl KicadBloodPane {
    /// `to`: another footprint.
    pub(in super::super) fn open_parts(&mut self, to: Option<String>) -> Result<(), String> {
        let held: BTreeSet<u64> = self.selected_footprints()?.into_iter().collect();
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        let shelf = sheet.doc.footprint_shelf(&[], to.as_deref())?;
        let kind = if to.is_some() { Kind::ExchangeParts } else { Kind::RenewParts };
        let (path, revision) = (sheet.doc.path().to_owned(), sheet.doc.revision());
        let mut form = Form { parts: Parts { shelf, to, held }, ..Form::new(kind, path, revision) };
        form.lay_out_parts();
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    pub(super) fn apply_parts(&mut self) -> Result<(), String> {
        let Some(form) = self.bulk.as_ref() else { return Ok(()) };
        let what = form.outcome()?;
        let ids = form.parts_plan()?.lines.iter().map(|l| l.id).collect();
        let (to, how, path, revision) = (form.parts.to.clone(), form.taking(), form.path.clone(), form.revision);
        let sheet = self.sheet()?;
        if sheet.doc.path() != path || sheet.doc.revision() != revision || sheet.doc.behind()? {
            return Err("The board changed meanwhile. Close this and open it again".into());
        }
        self.apply(&[Edit::RenewFootprints { ids, to: to.clone(), how }])?;
        let what = what.replacen("will change", "changed", 1);
        self.message = Some(match to {
            Some(_) => format!("{what}. Give the symbols this footprint too, or Update PCB brings the old one back"),
            None => format!("{what}. Run DRC"),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Form, Kind, Parts, told};
    use crate::engine::{FootprintLine, FootprintPlan, PadChanges, Taking};
    use std::path::PathBuf;

    #[test]
    fn an_update_says_what_it_does() {
        let line = |r: &str, what: &[&'static str], moved| FootprintLine {
            id: 1, reference: r.into(), footprint: "L:F".into(), pads: PadChanges { moved, ..Default::default() }, what: what.to_vec(),
        };
        let mut plan = FootprintPlan::default();
        assert!(told(&plan, false).is_err());
        plan.parts = 9;
        assert_eq!(told(&plan, false).unwrap_err(), "Nothing to change: the footprints meant are as in the library");
        plan.lines = vec![line("U1", &["drawing", "pads"], 2), line("U2", &["drawing", "footprint"], 0)];
        plan.skipped.insert("X:Y: not in any library".into(), vec!["J1".into()]);
        assert_eq!(
            told(&plan, false).unwrap(),
            "2 footprints will change (drawing 2, pads 1). Pads move, come or go on U1, and tracks may no longer meet them. J1 left as is: X:Y: not in any library"
        );
    }

    #[test]
    fn a_change_wants_to_know_for_which() {
        let mut f = Form { parts: Parts { to: Some("L:F".into()), ..Default::default() }, ..Form::new(Kind::ExchangeParts, PathBuf::new(), 0) };
        f.lay_out_parts();
        f.settle();
        assert_eq!(f.outcome().unwrap_err(), "Choose which footprints change");
        assert_eq!(f.taking(), Taking::usual(true));
        let mut f = Form::new(Kind::RenewParts, PathBuf::new(), 0);
        f.lay_out_parts();
        assert_eq!(f.taking(), Taking::usual(false));
    }
}
