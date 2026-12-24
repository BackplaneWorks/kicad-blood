//! Cleanup Tracks & Vias: what to look for, and in which copper. The form works it out after each
//! choice and says how much of what would go, before anything does.
use super::*;
use crate::engine::{cleanup::{Copper, Options, Why}, net_shown};

const SHORTS: &str = "Tracks and vias that join two nets";
const TWICE: &str = "Vias and tracks that are there twice, vias in pads";
const ONE_LAYER: &str = "Vias connected on one layer only";
const IN_LINE: &str = "Join tracks in line into one";
const LOOSE: &str = "Tracks with a loose end";
const IN_PADS: &str = "Tracks that never leave a pad";

/// The board's copper and what the choices make of it.
#[derive(Default)]
pub(super) struct Tidy {
    copper: Option<Copper>,
    edit: Option<Edit>,
}

impl Form {
    pub(super) fn lay_out_cleanup(&mut self, copper: impl Iterator<Item = String>) {
        self.head("What to clean up");
        // As KiCad has them at first.
        for (name, on) in [(TWICE, true), (IN_LINE, true), (LOOSE, true), (ONE_LAYER, true), (SHORTS, true), (IN_PADS, false)] {
            self.tick(name, on);
        }
        self.head("Only those");
        if !self.selected.is_empty() {
            self.tick("Selected now", false);
        }
        let nets: BTreeSet<String> = self.lines.iter().filter(|l| l.class == Class::Track || l.class.via()).map(|l| net_shown(&l.net)).filter(|n| !n.is_empty()).collect();
        let classes: BTreeSet<String> = self.classes.values().map(|c| c.class.clone()).filter(|c| !c.is_empty()).collect();
        self.one("On net", "any", nets);
        self.one("In net class", "any", classes);
        self.one("On layer", "any", copper);
    }

    /// What of the copper goes, in words. Keeps the edit that does it.
    pub(super) fn tidy_outcome(&mut self) -> Result<String, String> {
        self.tidy.edit = None;
        let copper = self.tidy.copper.as_ref().ok_or("The copper is not read")?;
        let options = Options {
            shorts: self.is(SHORTS),
            vias: self.is(TWICE),
            merge: self.is(IN_LINE),
            loose_tracks: self.is(LOOSE),
            loose_vias: self.is(ONE_LAYER),
            in_pads: self.is(IN_PADS),
        };
        if options == Options::default() {
            return Err("Tick what to clean up".into());
        }
        let meant: BTreeSet<u64> = self.lines.iter().filter(|l| l.class == Class::Track || l.class.via()).filter(|l| self.lets_through(l)).map(|l| l.id).collect();
        let found = copper.clean(options, &|id| !meant.contains(&id));
        if found.gone.is_empty() {
            return Err("Nothing to clean up".into());
        }
        let count = |why: &[Why]| found.gone.iter().filter(|g| why.contains(&g.0)).count();
        let parts = [
            (count(&[Why::DoubleVia]), "double via"),
            (count(&[Why::DoubleTrack]), "double track"),
            (count(&[Why::NoLength]), "track without length"),
            (count(&[Why::Short]), "short"),
            (count(&[Why::InPad]), "track inside a pad"),
            (count(&[Why::LooseTrack]), "loose track"),
            (count(&[Why::LooseVia]), "loose via"),
        ];
        let named = |(n, one): (usize, &str)| match one.split_once(' ') {
            // The word that takes the s is not the last.
            Some(("track", rest)) => format!("{} {rest}", counted(n, "track")),
            _ => counted(n, one),
        };
        let gone: Vec<String> = parts.into_iter().filter(|p| p.0 > 0).map(named).collect();
        let mut said = if gone.is_empty() { String::new() } else { format!("Deletes {}", gone.join(", ")) };
        let joined = count(&[Why::Joined]);
        if joined > 0 {
            let text = format!("oins {} to the one before", counted(joined, "track"));
            said = if said.is_empty() { format!("J{text}") } else { format!("{said}. J{text}") };
        }
        self.tidy.edit = Some(Edit::CleanUp { gone: found.gone.into_iter().map(|g| g.1).collect(), grown: found.grown });
        Ok(said)
    }
    pub(super) fn tidy_edit(&self) -> Result<(Edit, String), String> {
        let said = self.outcome()?;
        Ok((self.tidy.edit.clone().ok_or("Nothing to clean up")?, said))
    }
    fn lets_through(&self, l: &Line) -> bool {
        (!self.is("Selected now") || self.selected.contains(&l.id))
            && self.chosen("On net").is_none_or(|n| net_shown(&l.net) == n)
            && self.chosen("In net class").is_none_or(|c| self.classes.get(&l.net).is_some_and(|k| k.class == c))
            // A via counts by the layer it starts on, as in KiCad.
            && self.chosen("On layer").is_none_or(|y| l.layers.first().is_some_and(|f| f == y))
    }
}
impl Tidy {
    pub(super) fn read(doc: &mut crate::engine::Document) -> Result<Self, String> {
        Ok(Self { copper: Some(doc.copper()?), edit: None })
    }
}

/// How it reads once it is done.
pub(super) fn done(said: &str) -> String {
    said.replacen("Deletes", "Deleted", 1).replacen("Joins", "Joined", 1)
}
