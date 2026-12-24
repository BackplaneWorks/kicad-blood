//! The tracks and vias that belong together: along a line to the next junction, on to the pads, or
//! all that hangs on them. The rules are those of KiCad's "Select/Expand Connection", so that the
//! same key selects the same copper.
use super::review::Copper;
use super::*;
use std::collections::HashSet;

/// How far a selection grows along the copper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reach {
    /// Only what meets the ends.
    Next,
    /// To a via, a pad or where three tracks meet.
    Junction,
    Pad,
    Everything,
}

/// A track with its ends, or a via or pad with its centre, on the layers it has copper on.
struct Piece {
    owner: u32,
    kind: u32,
    ends: Vec<XY>,
    copper: Vec<Copper>,
}
impl Piece {
    fn on(&self, layers: &[i32]) -> bool {
        self.copper.iter().any(|c| layers.contains(&c.layer))
    }
    fn layers(&self) -> Vec<i32> {
        self.copper.iter().map(|c| c.layer).collect()
    }
    /// On one of `layers`. The middle of a via is always in it.
    fn holds(&self, p: XY, layers: &[i32]) -> bool {
        self.copper.iter().any(|c| layers.contains(&c.layer) && c.holds(p, 0., None))
    }
}

/// Ends closer than this are the same point. KiCad wants them equal to the nanometre and so leaves
/// out tracks that its own router put one nanometre beside a pad's centre; here they belong to it.
const NEAR: f64 = 1e-5;
fn cell(p: XY) -> (i64, i64) {
    ((p[0] / NEAR).floor() as i64, (p[1] / NEAR).floor() as i64)
}

/// The copper of one net.
struct Net {
    /// At most `NEAR`.
    near: f64,
    pieces: Vec<Piece>,
    by_owner: HashMap<u32, usize>,
    /// Which pieces have an end or their centre there.
    places: HashMap<(i64, i64), Vec<usize>>,
}
impl Net {
    fn new(near: f64) -> Self {
        Self { near, pieces: vec![], by_owner: HashMap::new(), places: HashMap::new() }
    }
    fn add(&mut self, owner: u32, kind: u32, copper: Copper) {
        if let Some(&i) = self.by_owner.get(&owner) {
            return self.pieces[i].copper.push(copper);
        }
        let mut ends = copper.ends();
        if kind != KB_ITEM_TRACK {
            // An oval pad is a line between the centres of its round ends.
            let n = ends.len() as f64;
            ends = vec![[ends.iter().map(|e| e[0]).sum::<f64>() / n, ends.iter().map(|e| e[1]).sum::<f64>() / n]];
        }
        let i = self.pieces.len();
        self.by_owner.insert(owner, i);
        for e in &ends {
            let at = self.places.entry(cell(*e)).or_default();
            if !at.contains(&i) {
                at.push(i);
            }
        }
        self.pieces.push(Piece { owner, kind, ends, copper: vec![copper] });
    }
    /// The pieces of a kind that end or are centred at `p`.
    fn at(&self, p: XY, kind: u32) -> Vec<usize> {
        let (x, y) = cell(p);
        let mut out: Vec<usize> = (-1..=1)
            .flat_map(|dx| (-1..=1).map(move |dy| (x + dx, y + dy)))
            .filter_map(|c| self.places.get(&c))
            .flatten()
            .copied()
            .filter(|&i| self.pieces[i].kind == kind && self.pieces[i].ends.iter().any(|e| (e[0] - p[0]).hypot(e[1] - p[1]) < self.near))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
    /// The via that `p` is in: one centred there before others, one not seen before one that was.
    fn via(&self, p: XY, layers: &[i32], seen: &HashSet<usize>) -> Option<usize> {
        let centred = self.at(p, KB_ITEM_VIA).into_iter().filter(|&i| self.pieces[i].on(layers));
        centred.min_by_key(|i| seen.contains(i)).or_else(|| {
            let vias = self.pieces.iter().enumerate().filter(|(_, v)| v.kind == KB_ITEM_VIA && v.holds(p, layers));
            vias.map(|v| v.0).min_by_key(|i| seen.contains(i))
        })
    }
    /// `from` and the tracks and vias reached from it. Its own pads do not stop it.
    fn grow(&self, from: &[u32], reach: Reach) -> HashSet<u32> {
        self.walk(from, reach).0
    }
    /// The same, and all that was met on the way, pads too.
    fn walk(&self, from: &[u32], reach: Reach) -> (HashSet<u32>, HashSet<u32>) {
        let from: Vec<usize> = from.iter().filter_map(|o| self.by_owner.get(o).copied()).collect();
        let is = |i: usize, kind: u32| self.pieces[i].kind == kind;
        let mut out: HashSet<usize> = from.iter().copied().filter(|&i| !is(i, KB_ITEM_PAD)).collect();
        let mut seen: HashSet<usize> = HashSet::new();
        for &start in &from {
            if seen.contains(&start) {
                continue;
            }
            let s = &self.pieces[start];
            let mut open: Vec<(XY, Vec<i32>)> = s.ends.iter().map(|e| (*e, s.layers())).collect();
            let mut next = vec![];
            while let Some((p, layers)) = open.pop() {
                let via = self.via(p, &layers, &seen);
                let pad = self.at(p, KB_ITEM_PAD).into_iter().find(|&i| self.pieces[i].on(&layers));
                let tracks: Vec<usize> = self.at(p, KB_ITEM_TRACK).into_iter().filter(|&i| self.pieces[i].on(&layers)).collect();
                let pad_stops = pad.is_some_and(|i| !from.contains(&i));
                let stops = match reach {
                    Reach::Junction => tracks.len() > 2 || via.is_some() || pad_stops,
                    Reach::Pad => pad_stops,
                    Reach::Next | Reach::Everything => false,
                };
                if stops {
                    continue;
                }
                if let Some(i) = pad.filter(|i| seen.insert(*i)) {
                    next.push((self.pieces[i].ends[0], self.pieces[i].layers()));
                }
                for i in tracks {
                    out.insert(i);
                    if seen.insert(i) {
                        let t = &self.pieces[i];
                        let far = |e: &&XY| (e[0] - p[0]).hypot(e[1] - p[1]) >= self.near;
                        next.extend(t.ends.iter().filter(far).map(|e| (*e, t.layers())));
                    }
                }
                if let Some(i) = via {
                    out.insert(i);
                    if seen.insert(i) {
                        let v = &self.pieces[i];
                        let layers = v.layers();
                        // Tracks may end anywhere in it.
                        let tracks = self.pieces.iter().filter(|t| t.kind == KB_ITEM_TRACK);
                        let inside = tracks.flat_map(|t| t.ends.iter().map(move |e| (t, e))).filter(|(t, e)| v.holds(**e, &t.layers()));
                        next.extend(inside.map(|(_, e)| (*e, layers.clone())));
                        next.push((v.ends[0], layers.clone()));
                    }
                }
                if reach == Reach::Next {
                    next.clear();
                }
                open.append(&mut next);
            }
        }
        seen.extend(from);
        let owners = |all: HashSet<usize>| all.into_iter().map(|i| self.pieces[i].owner).collect();
        (owners(out), owners(seen))
    }
}

impl Doc {
    /// For each of these pads, tracks and vias, by their place in the list of items, what it is
    /// joined to by copper other than zones, itself included.
    pub(super) fn joined_to(&mut self, items: &[u32]) -> R<Vec<HashSet<u32>>> {
        let name = |doc: &Self, i: u32| -> R<String> {
            let t = doc.items.get(i as usize).ok_or("Invalid item")?;
            Ok(doc.text_at(t.net_off, t.net_len)?.to_owned())
        };
        let mut nets: HashMap<String, Net> = HashMap::new();
        for &i in items {
            nets.entry(name(self, i)?).or_insert_with(|| Net::new(NEAR));
        }
        self.each_copper(|net, item, owner, t| {
            if let (Some(net), KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD) = (nets.get_mut(net), t.kind) {
                net.add(owner, t.kind, Copper::new(item, owner, t.kind));
            }
        })?;
        items.iter().map(|&i| Ok(nets[&name(self, i)?].walk(&[i], Reach::Everything).1)).collect()
    }
    /// The tracks and vias reached from these items: exactly `reach` far, or with `None` as far as
    /// the first step that adds something.
    pub(super) fn connection(&mut self, ids: &[u64], reach: Option<Reach>) -> R<Vec<u64>> {
        #[cfg(not(test))]
        let near = NEAR;
        #[cfg(test)]
        let near = if tests::EXACT.get() { 4e-7 } else { NEAR };
        if self.kind != KB_DOC_BOARD {
            return Err("Only a board has tracks".into());
        }
        let ids: HashSet<u64> = ids.iter().copied().collect();
        // A footprint's pads go by its own id.
        let mut nets: HashMap<&str, (Vec<u32>, Net)> = HashMap::new();
        for i in (0..self.items.len() as u32).filter(|&i| ids.contains(&self.ids[i as usize])) {
            let t = self.items[i as usize];
            if t.net_len > 0 && matches!(t.kind, KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD) {
                nets.entry(self.text_at(t.net_off, t.net_len)?).or_insert_with(|| (vec![], Net::new(near))).0.push(i);
            }
        }
        self.each_copper(|net, item, owner, t| {
            if let (Some((_, net)), KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_PAD) = (nets.get_mut(net), t.kind) {
                net.add(owner, t.kind, Copper::new(item, owner, t.kind));
            }
        })?;
        let steps = reach.map_or(vec![Reach::Junction, Reach::Pad, Reach::Everything], |r| vec![r]);
        let mut out: Vec<u64> = vec![];
        for step in steps {
            let found = nets.values().flat_map(|(from, net)| net.grow(from, step));
            out = found.map(|i| self.ids[i as usize]).collect();
            if out.iter().any(|id| !ids.contains(id)) {
                break;
            }
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// Points only join when they are equal, as in KiCad.
        pub(super) static EXACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn add(net: &mut Net, owner: u32, kind: u32, layer: i32, shape: Shape) {
        net.add(owner, kind, Copper::new(&Item { id: 0, layer, color: 0, shape }, owner, kind));
    }
    /// Pad 0, tracks 1 and 2, via 3, on the other side track 4 to a junction with 5 and 6; 5 ends
    /// on the oval pad 7, `beside` its centre, from which 8 goes on.
    fn net(beside: f64) -> Net {
        let mut n = Net::new(NEAR);
        let round = |p, r| Shape::Circle(p, r, 0.);
        add(&mut n, 0, KB_ITEM_PAD, 0, round([0., 0.], 0.4));
        for layer in [0, 2] {
            add(&mut n, 3, KB_ITEM_VIA, layer, round([9., 4.], 0.4));
        }
        add(&mut n, 7, KB_ITEM_PAD, 2, Shape::Line([29. + beside, 4.], [31. + beside, 4.], 1.));
        for (o, l, a, b) in [
            (1, 0, [0., 0.], [5., 0.]),
            (2, 0, [5., 0.], [9., 4.1]),
            (4, 2, [9., 4.], [20., 4.]),
            (5, 2, [20., 4.], [30., 4.]),
            (6, 2, [20., 4.], [20., 9.]),
            (8, 2, [30., 4.], [40., 4.]),
            // Its copper covers the corner between 1 and 2, but it does not end there.
            (9, 0, [5.05, 0.05], [5.05, 1.]),
        ] {
            add(&mut n, o, KB_ITEM_TRACK, l, Shape::Line(a, b, 0.2));
        }
        n
    }

    #[test]
    fn a_selection_grows_to_the_junction_then_the_pad_then_all() {
        let from = |o: u32, reach| {
            let mut v: Vec<u32> = net(0.).grow(&[o], reach).into_iter().collect();
            v.sort_unstable();
            v
        };
        assert_eq!(from(1, Reach::Junction), [1, 2]);
        assert_eq!(from(4, Reach::Junction), [4]);
        assert_eq!(from(1, Reach::Next), [1, 2]);
        assert_eq!(from(3, Reach::Next), [3, 4]);
        // Track 2 ends in the via, not at its centre.
        assert_eq!(from(1, Reach::Pad), [1, 2, 3, 4, 5, 6]);
        assert_eq!(from(8, Reach::Pad), [8]);
        assert_eq!(from(8, Reach::Everything), [1, 2, 3, 4, 5, 6, 8]);
        // From a pad, both ways.
        assert_eq!(from(7, Reach::Junction), [5, 8]);
        // Tracks that meet beside a pad's centre go on past it.
        assert_eq!(net(0.1).grow(&[8], Reach::Junction).len(), 2);
    }

    /// KICAD_TEST_CLIPS has what KiCad copied before the key U and after each time it was pressed,
    /// on KICAD_TEST_BOARD: `a-0.txt`, `a-1.txt`, and so on. Each step here selects the same.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_CLIPS and the real Blood library"]
    fn a_selection_grows_as_in_kicad() {
        let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        EXACT.set(true);
        let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
        let mut files: Vec<PathBuf> = std::fs::read_dir(env("KICAD_TEST_CLIPS")).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        let read = |f: &PathBuf| -> BTreeSet<String> {
            let clip = sexpr::parse(&std::fs::read_to_string(f).unwrap()).unwrap();
            clip.items().iter().filter_map(|n| n.get("uuid")).map(|u| u.arg(0)).collect()
        };
        let mut other = 0;
        for pair in files.windows(2).filter(|p| !p[1].to_string_lossy().ends_with("-0.txt")) {
            let (before, after) = (read(&pair[0]), read(&pair[1]));
            let ids: Vec<u64> = before.iter().map(|u| doc.find(u).unwrap()).collect();
            let found = doc.connection(&ids, None).unwrap();
            let mut now: BTreeSet<String> = found.into_iter().map(|id| doc.uuid(id).unwrap()).collect();
            now.extend(before.iter().cloned());
            let gone: Vec<_> = after.difference(&now).collect();
            let extra: Vec<_> = now.difference(&after).collect();
            let name = pair[1].file_name().unwrap().to_string_lossy();
            eprintln!("result: {name}: {} to {}, missing {gone:?} extra {extra:?}", before.len(), after.len());
            other += usize::from(!gone.is_empty() || !extra.is_empty());
        }
        assert_eq!(other, 0);
    }

    /// Every kind of item locked and unlocked, tracks and vias resized, each in one step. The copy
    /// in KICAD_TEST_OUT is for KiCad to read.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
    fn many_items_change_in_one_step() {
        let env = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
        let before = doc.text().unwrap();
        let ids: BTreeSet<u64> = doc.scene().unwrap().items().iter().map(|i| i.id).collect();
        let mut kinds: BTreeMap<String, Vec<u64>> = BTreeMap::new();
        for id in ids {
            // Pads and parts of footprints have no line of their own to lock.
            if let (Ok(_), Ok((kind, false))) = (doc.uuid(id), doc.kind(id)) {
                kinds.entry(kind).or_default().push(id);
            }
        }
        let set = |ids: &[u64], key: &str, value: &str| Edit::SetProperties { changes: ids.iter().map(|i| (*i, key.into(), value.into())).collect() };
        let some: Vec<u64> = kinds.values().flat_map(|v| v.iter().take(40).copied()).collect();
        doc.apply(&set(&some, "Locked", "yes")).unwrap();
        assert!(some.iter().all(|id| doc.kind(*id).unwrap().1));
        let locked = doc.text().unwrap();
        doc.apply(&set(&some, "Locked", "no")).unwrap();
        assert!(some.iter().all(|id| !doc.kind(*id).unwrap().1));
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == locked);
        let (tracks, vias) = (&kinds["track"][..40], &kinds["via"][..40]);
        doc.apply(&set(tracks, "Width", "0.777 mm")).unwrap();
        let sizes = vias.iter().flat_map(|id| [(*id, "Size".into(), "0.999 mm".into()), (*id, "Drill".into(), "0.555 mm".into())]);
        doc.apply(&Edit::SetProperties { changes: sizes.collect() }).unwrap();
        std::fs::write(env("KICAD_TEST_OUT").join("many.kicad_pcb"), doc.text().unwrap()).unwrap();
        eprintln!("result: {} locked, 40 tracks, 40 vias", some.len());
        for _ in 0..3 {
            doc.undo().unwrap();
        }
        assert!(doc.text().unwrap() == before);
    }
}
