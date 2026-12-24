//! Every net of a board with what it is made of, for the net inspector.
use super::review::Copper;
use super::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetRow {
    pub name: String,
    pub class: String,
    pub pads: usize,
    pub vias: usize,
    /// In mm: along the tracks, and down the vias.
    pub tracks: f64,
    pub down: f64,
    /// Connections still to be made.
    pub open: usize,
}
impl NetRow {
    pub fn length(&self) -> f64 {
        self.tracks + self.down
    }
}

/// The classes nets were found to belong to, for as long as the project stays the same.
#[derive(Default)]
pub(super) struct Classes {
    project: Vec<u8>,
    known: HashMap<String, String>,
}

impl Doc {
    pub(super) fn net_rows(&mut self, path: &Path) -> R<Vec<NetRow>> {
        if self.kind != KB_DOC_BOARD {
            return Ok(vec![]);
        }
        let mut rows: BTreeMap<String, (NetRow, Vec<usize>)> = BTreeMap::new();
        for i in 0..self.items.len() {
            let t = self.items[i];
            if t.net_len == 0 {
                continue;
            }
            let name = self.text_at(t.net_off, t.net_len)?;
            if !rows.contains_key(name) {
                rows.insert(name.to_owned(), (NetRow { name: name.to_owned(), ..NetRow::default() }, vec![]));
            }
            let (row, items) = rows.get_mut(name).expect("just put there");
            match t.kind {
                KB_ITEM_PAD => row.pads += 1,
                KB_ITEM_VIA => row.vias += 1,
                KB_ITEM_TRACK => {}
                _ => continue,
            }
            if t.kind != KB_ITEM_PAD {
                items.push(i);
            }
        }
        for u in self.unrouted()? {
            if let Some((row, _)) = rows.get_mut(&u.net) {
                row.open = u.lines.len();
            }
        }
        let project = path.with_extension("kicad_pro");
        let text = std::fs::read(&project).unwrap_or_default();
        if text != self.classes_known.project {
            self.classes_known = Classes { project: text, known: HashMap::new() };
        }
        let depths = self.depths()?;
        let mut pads: HashMap<String, Vec<Copper>> = HashMap::new();
        self.each_copper(|net, item, owner, t| {
            if t.kind == KB_ITEM_PAD && rows.get(net).is_some_and(|r| r.0.vias > 0) {
                match pads.get_mut(net) {
                    Some(all) => all.push(Copper::new(item, owner, t.kind)),
                    None => drop(pads.insert(net.to_owned(), vec![Copper::new(item, owner, t.kind)])),
                }
            }
        })?;
        let mut out = Vec::with_capacity(rows.len());
        for (name, (mut row, items)) in rows {
            (row.tracks, row.down) = self.lengths(&name, &items, &depths, Some(pads.get(&name).map_or(&[], Vec::as_slice)))?;
            if !self.classes_known.project.is_empty() {
                row.class = match self.classes_known.known.get(&name) {
                    Some(class) => class.clone(),
                    None => {
                        let found = dispatch("pcb.query_netclass", &serde_json::json!({ "project": project, "net": name }))?;
                        let class = found["primary"].as_str().unwrap_or("Default").to_owned();
                        self.classes_known.known.insert(name, class.clone());
                        class
                    }
                };
            }
            out.push(row);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every net's length, written for KiCad's own rule to be compared with.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
    fn every_net_has_its_length() {
        let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
        let mut doc = Document::open(&board).unwrap();
        doc.scene().unwrap();
        println!("reply: {}", dispatch("pcb.query_netclass", &serde_json::json!({ "project": board.with_extension("kicad_pro"), "net": "GND" })).unwrap());
        for round in ["first", "again"] {
            let began = std::time::Instant::now();
            let rows = doc.net_rows().unwrap();
            println!("nets: {} {round} in {:?}", rows.len(), began.elapsed());
            assert_eq!(rows.iter().map(|r| (r.name.clone(), r.pads)).collect::<Vec<_>>(), doc.nets().unwrap());
            if let Some(out) = std::env::var_os("KICAD_TEST_OUT") {
                let line = |r: &NetRow| format!("{}\t{}\t{}\t{}\t{:.6}\t{:.6}\t{}\n", r.name, r.class, r.pads, r.vias, r.tracks, r.down, r.open);
                std::fs::write(PathBuf::from(out).join("nets.tsv"), rows.iter().map(line).collect::<String>()).unwrap();
            }
        }
    }
}
