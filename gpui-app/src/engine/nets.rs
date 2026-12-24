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
    /// Where the pads of these parts are, by the part's reference and the pad's net.
    pub(super) fn pads_of(&mut self, parts: &BTreeSet<String>) -> R<HashMap<(String, String), Vec<XY>>> {
        let mut out: HashMap<(String, String), Vec<XY>> = HashMap::new();
        if self.kind != KB_DOC_BOARD {
            return Ok(out);
        }
        let mut found: HashMap<u32, &str> = HashMap::new();
        for part in parts {
            // One that is not on the board, or there twice, has no pads to show.
            if let Some(&i) = Session::find(self, part).ok().and_then(|id| self.index.get(&id)) {
                found.insert(i as u32, part);
            }
        }
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_PAD && t.net_len > 0) {
            if let Some(part) = found.get(&t.parent) {
                let net = self.text_at(t.net_off, t.net_len)?;
                out.entry(((*part).to_owned(), net.to_owned())).or_default().push(xy(t.at_x, t.at_y));
            }
        }
        Ok(out)
    }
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

    #[test]
    #[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
    fn the_pads_of_a_part_are_where_it_has_them() {
        let mut doc = Document::open(&PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap())).unwrap();
        let board = crate::editors::sexpr::parse(&doc.text().unwrap()).unwrap();
        let num = |n: &sexpr::Sexpr, i: usize| n.num(i).unwrap_or(0.);
        let (mut parts, mut want) = (BTreeSet::new(), 0);
        for f in board.all("footprint") {
            let name = f.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1)).unwrap_or_default();
            let unique = board.all("footprint").filter(|g| g.all("property").any(|p| p.arg(0) == "Reference" && p.arg(1) == name)).count() == 1;
            if !unique || parts.len() == 40 || name.is_empty() {
                continue;
            }
            let at = f.at(&["transform", "translate"]).or(f.get("at")).unwrap();
            let angle = f.at(&["transform", "rotate"]).map_or_else(|| num(at, 2), |r| num(r, 0));
            let (s, c) = angle.to_radians().sin_cos();
            let mut mine = vec![];
            for pad in f.all("pad").filter(|p| p.get("net").is_some_and(|n| !n.items().last().is_none_or(|v| v.text().is_empty()))) {
                let p = pad.get("at").unwrap();
                mine.push([num(at, 0) + num(p, 0) * c + num(p, 1) * s, num(at, 1) - num(p, 0) * s + num(p, 1) * c]);
            }
            let got: Vec<XY> = doc.pads_of(&BTreeSet::from([name.to_string()])).unwrap().into_values().flatten().collect();
            assert_eq!(got.len(), mine.len(), "{name}");
            for p in &mine {
                assert!(got.iter().any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 2e-6), "{name} {p:?} {got:?}");
            }
            want += mine.len();
            parts.insert(name.to_string());
        }
        let began = std::time::Instant::now();
        assert_eq!(doc.pads_of(&parts).unwrap().values().map(Vec::len).sum::<usize>(), want);
        println!("fill: {} parts, {want} pads in {:?}", parts.len(), began.elapsed());
        assert!(doc.pads_of(&BTreeSet::from(["NOT THERE".into()])).unwrap().is_empty());
    }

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
