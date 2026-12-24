//! Properties: all that can be changed of the selected items of a board, in one form. What is typed is tried on
//! copies first, so that the rows follow each other and what is wrong is said before anything changes.
use super::*;

/// More than this would be slow to try at every key.
const MOST: usize = 200;
type Row = (String, String);

#[derive(Default)]
pub(super) struct Own {
    ids: Vec<u64>,
    /// "Via", "Footprint R1" or "3 items".
    pub(super) name: String,
    /// As the items are now.
    base: Vec<Row>,
    /// As the rows were last filled in, to tell what was typed since.
    shown: HashMap<String, String>,
    /// What is to change, in the order of the rows.
    given: Vec<Row>,
    lists: HashMap<String, Vec<String>>,
    fault: Option<String>,
}

fn find<'a>(rows: &'a [Row], key: &str) -> Option<&'a str> {
    rows.iter().find(|r| r.0 == key).map(|r| r.1.as_str())
}
fn text_of(value: &Value) -> Option<&str> {
    match value {
        Value::Head => None,
        Value::Tick(on) => Some(if *on { "yes" } else { "no" }),
        Value::One(all, at) => all.get(*at).map(String::as_str),
        Value::Text(text) => Some(&text.text),
    }
}
/// The same changes in the orders that they may be possible in: a via never has a drill wider than itself.
fn orders(changes: &[Row]) -> Vec<Vec<Row>> {
    let mut all = vec![changes.to_vec()];
    let drill = changes.iter().position(|c| c.0 == "Drill");
    if let (Some(d), Some(s)) = (drill, changes.iter().position(|c| c.0 == "Size")) {
        let mut other = changes.to_vec();
        other.swap(d, s);
        all.push(other);
    }
    all
}

impl Form {
    pub(super) fn lay_out_own(&mut self, rows: &[Row]) {
        if self.fields.is_empty() {
            let name = self.own.name.clone();
            self.head(&name);
        }
        let active = self.fields.get(self.active).filter(|f| !matches!(f.value, Value::Head)).map(|f| f.name.clone());
        let mut old: Vec<Field> = self.fields.drain(1..).collect();
        // The texts of a part can say "yes" and mean no answer.
        let texts = rows.iter().position(|r| r.0 == "Reference").unwrap_or(rows.len());
        let mut shown = HashMap::new();
        for (i, (key, now)) in rows.iter().enumerate() {
            let value = find(&self.own.given, key).unwrap_or(now).to_owned();
            // A line someone types in stays as it is, with its caret.
            if let Some(at) = old.iter().position(|f| f.name == *key && matches!(f.value, Value::Text(_)) && text_of(&f.value) == Some(&value)) {
                self.fields.push(old.swap_remove(at));
            } else {
                let list = self.own.lists.get(key).filter(|l| !l.is_empty());
                let flag = i < texts && list.is_none_or(|l| l.iter().all(|c| c == "yes" || c == "no"));
                let answer = matches!(find(&self.own.base, key).unwrap_or(now), "yes" | "no");
                let made = match list {
                    _ if flag && answer => Value::Tick(value == "yes"),
                    Some(list) => {
                        let mut all = list.clone();
                        let at = all.iter().position(|c| *c == value).unwrap_or_else(|| {
                            all.insert(0, value.clone());
                            0
                        });
                        Value::One(all, at)
                    }
                    None => Value::Text(TextBox::line(value.clone())),
                };
                self.fields.push(Field::new(key.clone(), made));
            }
            shown.insert(key.clone(), value);
        }
        self.own.shown = shown;
        self.active = active.and_then(|name| self.fields.iter().position(|f| f.name == name)).unwrap_or_else(|| {
            let first = |is: fn(&Value) -> bool| self.fields.iter().position(|f| is(&f.value));
            first(|v| matches!(v, Value::Text(_))).or_else(|| first(|v| !matches!(v, Value::Head))).unwrap_or(0)
        });
    }
    /// What is to change now, or nothing when that is as before.
    fn newly_given(&self) -> Option<Vec<Row>> {
        let mut given = vec![];
        for f in &self.fields {
            let Some(now) = text_of(&f.value) else { continue };
            let typed = self.own.shown.get(&f.name).is_some_and(|s| s != now) || find(&self.own.given, &f.name).is_some();
            if typed && find(&self.own.base, &f.name) != Some(now) {
                given.push((f.name.clone(), now.to_owned()));
            }
        }
        (given != self.own.given).then_some(given)
    }
    pub(super) fn own_edit(&self) -> Result<(Edit, String), String> {
        let own = &self.own;
        if let Some(e) = &own.fault {
            return Err(e.clone());
        }
        if own.given.is_empty() {
            return Err("Nothing is changed yet".into());
        }
        let changes = own.ids.iter().flat_map(|&id| own.given.iter().map(move |(k, v)| (id, k.clone(), v.clone()))).collect();
        let names: Vec<&str> = own.given.iter().map(|g| g.0.as_str()).collect();
        let whom = if own.ids.len() > 1 { format!(" of {}", own.name) } else { String::new() };
        Ok((Edit::SetProperties { changes }, format!("Changes {}{whom}", names.join(", "))))
    }
}

impl KicadBloodPane {
    pub(super) fn open_own(&mut self) -> Result<(), String> {
        let sheet = self.sheet()?;
        if sheet.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        if sheet.tools.selection.is_empty() {
            let at = sheet.view.cursor.ok_or("Nothing is selected")?;
            let reach = 1. / sheet.view.px_per_mm();
            let id = sheet.doc.hit_seen(at, 5. * reach, &sheet.scene)?.ok_or("Nothing is selected")?;
            // A pad is smaller than its part or the tracks that end on it, so it is what was meant.
            let layer = sheet.tools.layer.clone();
            if matches!(sheet.doc.kind(id)?.0.as_str(), "footprint" | "track") && sheet.doc.pad_at(at, 0., &layer)?.is_some() {
                return self.open_pad();
            }
            sheet.tools.selection = [id].into();
        }
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        if ids.len() > MOST {
            return Err(format!("Select at most {MOST} items, or change them with Edit Tracks & Vias or Edit Text & Graphics"));
        }
        let fields = several::fields(sheet)?;
        let of = |key: &str| fields.iter().find(|f| f.0 == key).map(|f| f.1.clone()).unwrap_or_default();
        let kind = of("Kind");
        let mut name = kind.clone();
        if let Some(first) = name.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let name = match ids.len() {
            1 if !of("Reference").is_empty() => format!("{name} {}", of("Reference")),
            1 => name,
            n => counted(n, "item"),
        };
        let base: Vec<Row> = fields.into_iter().filter(|f| f.2).map(|f| (f.0, f.1)).collect();
        if base.is_empty() {
            return Err("This item has nothing to edit".into());
        }
        let mut form = Form::new(Kind::Own, sheet.doc.path().to_owned(), sheet.doc.revision());
        form.own = Own { ids, name, base: base.clone(), ..Own::default() };
        if matches!(kind.as_str(), "track" | "arc" | "zone") {
            form.own.lists.insert("Layer".into(), sheet.copper());
        }
        self.lists_for(&mut form.own, &base);
        form.lay_out_own(&base);
        self.bulk = Some(form);
        Ok(())
    }
    fn lists_for(&mut self, own: &mut Own, rows: &[Row]) {
        for (key, _) in rows {
            if !own.lists.contains_key(key) {
                let list = self.choices(key);
                own.lists.insert(key.clone(), list);
            }
        }
    }
    /// The rows after what was typed.
    pub(super) fn settle_own(&mut self) {
        let Some(mut form) = self.bulk.take_if(|f| f.kind == Kind::Own) else { return };
        if let Some(given) = form.newly_given() {
            match self.tried(&form.own, given) {
                Ok((rows, given)) => {
                    self.lists_for(&mut form.own, &rows);
                    form.own.fault = None;
                    form.own.given = given;
                    form.lay_out_own(&rows);
                }
                Err((e, given)) => {
                    form.own.fault = Some(e);
                    form.own.given = given;
                }
            }
        }
        self.bulk = Some(form);
    }
    /// The rows that the items would have with these changes, and the changes in an order that works.
    fn tried(&mut self, own: &Own, given: Vec<Row>) -> Result<(Vec<Row>, Vec<Row>), (String, Vec<Row>)> {
        let sheet = match self.sheet() {
            Ok(sheet) => sheet,
            Err(e) => return Err((e, given)),
        };
        let mut attempt = |given: &[Row]| -> Result<(Vec<Row>, Vec<Row>), String> {
            let mut first = None;
            for order in orders(given) {
                match own.ids.iter().map(|&id| sheet.doc.tried(id, &order)).collect::<Result<Vec<_>, _>>() {
                    Ok(all) => {
                        let rows = several::common(all.into_iter().map(Ok), false)?;
                        return Ok((rows.into_iter().filter(|f| f.2).map(|f| (f.0, f.1)).collect(), order));
                    }
                    Err(e) => first = first.or(Some(e)),
                }
            }
            Err(first.unwrap_or_default())
        };
        // What was typed in a row that another choice takes away goes with it.
        let here = |rows: &[Row], given: &[Row]| given.iter().all(|g| rows.iter().any(|r| r.0 == g.0));
        let error = match attempt(&given) {
            Ok((rows, order)) if here(&rows, &order) => return Ok((rows, order)),
            Ok(_) => None,
            Err(e) => Some(e),
        };
        let lasting: Vec<Row> = given.iter().filter(|g| find(&own.base, &g.0).is_some()).cloned().collect();
        if let Ok((rows, _)) = attempt(&lasting) {
            let left: Vec<Row> = given.iter().filter(|g| rows.iter().any(|r| r.0 == g.0)).cloned().collect();
            if left.len() < given.len() {
                if let Ok(found) = attempt(&left) {
                    return Ok(found);
                }
            }
        }
        Err((error.unwrap_or_else(|| "These do not go together".into()), given))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::*;
    use core::prelude::v1::test;

    fn rows(all: &[(&str, &str)]) -> Vec<Row> {
        all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }
    fn form() -> Form {
        let base = rows(&[("Layer", "F.Cu"), ("Size", "0.6"), ("Locked", "no"), ("Reference", "R1"), ("Value", "yes")]);
        let mut f = blank(Kind::Own);
        f.own = Own { ids: vec![7, 8], name: "2 items".into(), base: base.clone(), ..Own::default() };
        f.own.lists.insert("Layer".into(), vec!["F.Cu".into(), "B.Cu".into()]);
        f.lay_out_own(&base);
        f
    }

    #[test]
    fn rows_are_made_for_what_they_hold() {
        let f = form();
        let sorts: Vec<&str> = f.fields.iter().map(|f| match f.value {
            Value::Head => "head",
            Value::Tick(_) => "tick",
            Value::One(..) => "list",
            Value::Text(_) => "text",
        }).collect();
        assert_eq!(sorts, ["head", "list", "text", "tick", "text", "text"]);
        assert_eq!(f.fields[f.active].name, "Size");
        assert_eq!(f.own_edit().unwrap_err(), "Nothing is changed yet");
        assert!(f.newly_given().is_none());
    }

    #[test]
    fn only_what_was_typed_changes() {
        let mut f = form();
        set(&mut f, "Size", "0.80");
        set(&mut f, "Locked", "yes");
        f.own.given = f.newly_given().unwrap();
        assert_eq!(f.own.given, rows(&[("Size", "0.80"), ("Locked", "yes")]));
        // The engine says it in its own way, and has one more row now. What was typed stays.
        f.lay_out_own(&rows(&[("Layer", "F.Cu"), ("Size", "0.8"), ("Inner", "0.5"), ("Locked", "yes"), ("Reference", "R1"), ("Value", "yes")]));
        assert!(f.newly_given().is_none());
        assert_eq!(f.typed("Size").unwrap(), "0.80");
        let (edit, what) = f.own_edit().unwrap();
        let Edit::SetProperties { changes } = edit else { panic!() };
        assert_eq!(changes.len(), 4);
        assert_eq!((changes[0].0, changes[3].0, what.as_str()), (7, 8, "Changes Size, Locked of 2 items"));
        // Back to how it was is no change.
        set(&mut f, "Size", "0.6");
        assert_eq!(f.newly_given().unwrap(), rows(&[("Locked", "yes")]));
    }

    #[test]
    fn a_via_shrinks_with_its_drill() {
        let all = orders(&rows(&[("Net", "A"), ("Size", "0.3"), ("Drill", "0.1")]));
        assert_eq!(all[1], rows(&[("Net", "A"), ("Drill", "0.1"), ("Size", "0.3")]));
        assert_eq!(orders(&rows(&[("Size", "0.3")])).len(), 1);
    }
}
