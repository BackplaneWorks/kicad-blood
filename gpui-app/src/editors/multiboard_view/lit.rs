//! What a choice in another view means here, and a choice here in the views of the boards.
use super::{MbSchematic, ProbeEvent, same_place};
use crate::editors::multiboard::resolve_rel;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// The projects by which the views of a child board and of its schematic know it.
fn projects(base: &Path, files: &[&str]) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = files.iter().filter(|f| !f.trim().is_empty()).map(|f| resolve_rel(base, f).with_extension("kicad_pro")).collect();
    all.dedup();
    all
}

/// Whether the event comes from a view of one of these files.
pub fn about(event: &ProbeEvent, base: &Path, files: &[&str]) -> bool {
    event.project.as_ref().is_some_and(|p| projects(base, files).iter().any(|own| same_place(own, p)))
}

/// Adds these parts and pins of a child board to `events`, of which each project has one: a board can be there
/// more than once.
pub fn add(events: &mut Vec<ProbeEvent>, base: &Path, files: &[&str], references: &[&str], pins: &[(&str, &str)]) {
    for project in projects(base, files) {
        let at = events.iter().position(|e| e.project.as_ref() == Some(&project)).unwrap_or_else(|| {
            events.push(ProbeEvent { document: project.with_extension("kicad_pcb"), project: Some(project), ..ProbeEvent::default() });
            events.len() - 1
        });
        let e = &mut events[at];
        for r in references.iter().map(|r| (*r).to_owned()) {
            if !e.references.contains(&r) {
                e.references.push(r);
            }
        }
        for p in pins.iter().map(|(r, n)| ((*r).to_owned(), (*n).to_owned())) {
            if !e.pins.contains(&p) {
                e.pins.push(p);
            }
        }
    }
}

/// What is lit, by the places in the schematic.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lit {
    /// Board and connector.
    pub entries: BTreeSet<(usize, usize)>,
    pub links: BTreeSet<usize>,
    /// Connection and row.
    pub pins: BTreeSet<(usize, usize)>,
}

/// What `events` are about. A connection is lit when one of its pins is, or both its connectors.
pub fn lit<'a>(s: &MbSchematic, events: impl IntoIterator<Item = &'a ProbeEvent>) -> Lit {
    let mut out = Lit::default();
    let mut pins = BTreeSet::new();
    for event in events {
        for (i, m) in s.modules.iter().enumerate().filter(|(_, m)| about(event, &s.base, &[&m.pcb, &m.schematic])) {
            for (k, entry) in m.entries.iter().enumerate() {
                if event.references.contains(&entry.reference) {
                    out.entries.insert((i, k));
                }
                for pin in &entry.pins {
                    let named = event.pins.iter().any(|(r, n)| *r == entry.reference && *n == pin.number);
                    if named || (!pin.net.is_empty() && event.nets.contains(&pin.net)) {
                        out.entries.insert((i, k));
                        pins.insert((m.id.as_str(), entry.reference.as_str(), pin.number.as_str()));
                    }
                }
            }
        }
    }
    let whole = |module: &str, entry: &str| out.entries.iter().any(|&(i, k)| s.modules[i].id == module && s.modules[i].entries[k].reference == entry);
    for (i, c) in s.connections.iter().enumerate() {
        for (n, p) in c.pins.iter().enumerate() {
            if pins.contains(&(c.from_module.as_str(), c.from_entry.as_str(), p.from_pin.as_str())) || pins.contains(&(c.to_module.as_str(), c.to_entry.as_str(), p.to_pin.as_str())) {
                out.pins.insert((i, n));
                out.links.insert(i);
            }
        }
        if pins.is_empty() && whole(&c.from_module, &c.from_entry) && whole(&c.to_module, &c.to_entry) {
            out.links.insert(i);
        }
    }
    out
}

/// The connectors of a connection, or the pins of one of its rows.
pub fn of_link(s: &MbSchematic, link: usize, row: Option<usize>) -> Vec<ProbeEvent> {
    let mut events = vec![];
    let Some(c) = s.connections.get(link) else { return events };
    let pin = row.and_then(|r| c.pins.get(r));
    for (module, entry, pin) in [(&c.from_module, &c.from_entry, pin.map(|p| &p.from_pin)), (&c.to_module, &c.to_entry, pin.map(|p| &p.to_pin))] {
        let Some(m) = s.modules.iter().find(|m| m.id == *module) else { continue };
        let files = [m.pcb.as_str(), m.schematic.as_str()];
        match pin {
            Some(pin) if pin.is_empty() => {}
            Some(pin) => add(&mut events, &s.base, &files, &[], &[(entry, pin)]),
            None => add(&mut events, &s.base, &files, &[entry], &[]),
        }
    }
    events
}

pub fn of_entry(s: &MbSchematic, module: usize, entry: usize) -> Vec<ProbeEvent> {
    let mut events = vec![];
    if let Some((m, e)) = s.modules.get(module).and_then(|m| Some((m, m.entries.get(entry)?))) {
        add(&mut events, &s.base, &[&m.pcb, &m.schematic], &[&e.reference], &[]);
    }
    events
}
