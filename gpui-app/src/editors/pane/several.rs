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

impl KicadBloodPane {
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
