//! The inspector for more than one selected item: what they have in common, set on all at once.
use super::*;

type Properties = Vec<(String, String, bool)>;
pub(super) const DIFFERENT: &str = "(different)";

/// The fields all have, with their value where it is the same.
pub(super) fn common(all: impl Iterator<Item = Result<Properties, String>>, sheet: bool) -> Result<Properties, String> {
    let mut out: Option<Properties> = None;
    for fields in all {
        let fields = fields?;
        let Some(out) = &mut out else {
            out = Some(fields);
            continue;
        };
        let theirs: std::collections::HashMap<&str, (&str, bool)> = fields.iter().rev().map(|f| (f.0.as_str(), (f.1.as_str(), f.2))).collect();
        out.retain_mut(|f| {
            let Some((value, free)) = theirs.get(f.0.as_str()) else { return false };
            if f.1 != *value {
                f.1 = DIFFERENT.into();
            }
            // Two parts cannot share a number, and items of a sheet are moved with the mouse.
            f.2 &= *free && f.0 != "Reference" && !(sheet && matches!(f.0.as_str(), "X" | "Y" | "Angle"));
            true
        });
    }
    out.ok_or("Nothing is selected".into())
}

pub(super) fn fields(sheet: &mut Sheet) -> Result<Properties, String> {
    let of_sheet = sheet.doc.path().extension().is_some_and(|e| e == "kicad_sch");
    let Sheet { doc, tools, .. } = sheet;
    common(tools.selection.iter().map(|&id| doc.properties(id)), of_sheet)
}

/// What to say when copper was given the net `wanted`, and these are the nets it has now.
/// Copper joined to a pad has the net of the pad, as in KiCad.
fn kept(now: &[String], wanted: &str) -> Option<String> {
    let mut others = now.iter().filter(|n| *n != wanted);
    let first = others.next()?;
    let (count, name) = (1 + others.clone().count(), crate::engine::net_shown(first));
    let net = if name.is_empty() { "stays without a net".to_owned() } else { format!("stays on {name}") };
    Some(match now.len() {
        1 => format!("This {net}, like the copper it is joined to"),
        all if others.all(|n| n == first) => format!("{count} of {all} {net}, like the copper joined to them").replace("stays", if count == 1 { "stays" } else { "stay" }),
        all => format!("{count} of {all} keep their nets, those of the copper joined to them"),
    })
}

impl KicadBloodPane {
    /// What became of the nets that these edits of a board gave to copper, when not what was asked for.
    pub(super) fn net_kept(&mut self, edits: &[Edit]) -> Option<String> {
        if self.mode() != EditorMode::Pcb {
            return None;
        }
        let asked: Vec<(u64, &str)> = edits.iter().flat_map(|e| match e {
            Edit::SetProperty { id, key, value } if key == "Net" => vec![(*id, value.as_str())],
            Edit::SetProperties { changes } => changes.iter().filter(|c| c.1 == "Net").map(|c| (c.0, c.2.as_str())).collect(),
            _ => vec![],
        }).collect();
        let wanted = asked.first()?.1;
        let sheet = self.sheet().ok()?;
        let now: Vec<String> = asked.iter().filter_map(|a| Some(sheet.doc.properties(a.0).ok()?.into_iter().find(|p| p.0 == "Net")?.1)).collect();
        kept(&now, wanted)
    }
    /// On every selected item when this is one of them.
    pub(super) fn set_property(&mut self, id: u64, key: String, value: String) {
        let ids: Vec<u64> = self.sheet().map(|s| s.tools.selection.iter().copied().collect()).unwrap_or_default();
        self.commit(vec![if ids.len() > 1 && ids.contains(&id) {
            Edit::SetProperties { changes: ids.into_iter().map(|id| (id, key.clone(), value.clone())).collect() }
        } else {
            Edit::SetProperty { id, key, value }
        }]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn a_net_that_did_not_change_is_said() {
        let of = |now: &[&str]| kept(&now.iter().map(|n| n.to_string()).collect::<Vec<_>>(), "GND");
        assert_eq!(of(&["GND", "GND"]), None);
        assert_eq!(of(&["/A{slash}B"]).unwrap(), "This stays on /A/B, like the copper it is joined to");
        assert_eq!(of(&["GND", "VCC"]).unwrap(), "1 of 2 stays on VCC, like the copper joined to them");
        assert_eq!(of(&["VCC", "VCC", "GND"]).unwrap(), "2 of 3 stay on VCC, like the copper joined to them");
        assert_eq!(of(&["VCC", "+5V"]).unwrap(), "2 of 2 keep their nets, those of the copper joined to them");
    }

    #[test]
    fn only_what_all_have_is_shown() {
        let f = |k: &str, v: &str, e| (k.to_string(), v.to_string(), e);
        let a = vec![f("Kind", "symbol", false), f("X", "1", true), f("Reference", "R1", true), f("Value", "1k", true), f("Unit", "A", true)];
        let b = vec![f("Kind", "symbol", false), f("X", "2", true), f("Reference", "R2", true), f("Value", "1k", true)];
        assert_eq!(common([Ok(a.clone()), Ok(b)].into_iter(), true).unwrap(), [
            f("Kind", "symbol", false),
            f("X", DIFFERENT, false),
            f("Reference", DIFFERENT, false),
            f("Value", "1k", true),
        ]);
        assert_eq!(common([Ok(a.clone())].into_iter(), true).unwrap(), a);
        assert!(common([].into_iter(), true).is_err());
    }
}
