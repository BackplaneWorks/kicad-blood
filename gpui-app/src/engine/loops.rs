//! Tracks that a new route makes redundant: older ones between two places that it joins as well.
//! KiCad takes those away (`PLACEMENT_ALGO::removeLoops`, on unless switched off).
use super::*;

/// A track among the others of its net, new or on the board.
pub(super) struct Wire {
    pub layer: String,
    pub ends: [XY; 2],
    pub mid: Option<XY>,
    pub width: f64,
    pub locked: bool,
    pub new: bool,
}
impl Wire {
    fn line(&self) -> Vec<XY> {
        self.mid.map_or_else(|| self.ends.to_vec(), |m| super::super::arc_drag::curve([self.ends[0], m, self.ends[1]]))
    }
}
struct Net<'a> {
    wires: &'a [Wire],
    lands: &'a [Land],
    at: HashMap<(&'a str, At), Vec<usize>>,
    /// Those taken away so far.
    out: HashSet<usize>,
    /// Whether a line goes on from a new track to an older one.
    mixed: bool,
}
impl<'a> Net<'a> {
    fn new(wires: &'a [Wire], lands: &'a [Land]) -> Self {
        let mut at: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, w) in wires.iter().enumerate() {
            for p in w.ends {
                at.entry((&w.layer[..], key(p))).or_default().push(i);
            }
        }
        Self { wires, lands, at, out: HashSet::new(), mixed: false }
    }
    /// What ends at `p` and is still there.
    fn here(&self, layer: &str, p: At) -> Vec<usize> {
        self.at.get(&(layer, p)).into_iter().flatten().copied().filter(|i| !self.out.contains(i)).collect()
    }
    fn landed(&self, layer: &str, p: At) -> bool {
        self.lands.iter().any(|l| (l.layers.is_empty() || l.layers.iter().any(|n| n == layer)) && l.holds(p))
    }
    /// The one track that goes on from `i` at `p`: of the same width, with nothing else there.
    fn next(&self, i: usize, p: At) -> Option<usize> {
        let w = &self.wires[i];
        let [a, b] = self.here(&w.layer, p)[..] else { return None };
        let o = if a == i { b } else { a };
        let n = &self.wires[o];
        (o != i && (self.mixed || n.new == w.new) && !w.locked && !n.locked && (n.width - w.width).abs() < 1e-6 && !self.landed(&w.layer, p)).then_some(o)
    }
    /// The whole line that `i` is on: its corners and the tracks between them.
    fn line(&self, i: usize) -> (Vec<At>, Vec<usize>) {
        let ends = self.wires[i].ends.map(key);
        let (mut points, mut on) = (ends.to_vec(), vec![i]);
        for back in [false, true] {
            loop {
                let (p, last) = if back { (points[0], on[0]) } else { (points[points.len() - 1], on[on.len() - 1]) };
                let Some(o) = self.next(last, p).filter(|o| !on.contains(o)) else { break };
                let [a, b] = self.wires[o].ends.map(key);
                let far = if a == p { b } else { a };
                if back {
                    points.insert(0, far);
                    on.insert(0, o);
                } else {
                    points.push(far);
                    on.push(o);
                }
            }
        }
        (points, on)
    }
    /// Whether other copper touches one of these that would be left alone without it.
    /// What also ends right at `a` or `b`, or is a pad centred there, is not. The box of a pad says too little
    /// about its copper to count more than that.
    fn holds_more(&self, gone: &[usize], a: At, b: At) -> bool {
        // One that lies whole under a new one, no wider, loses nothing.
        let under = |w: &Wire| {
            let [p, q] = w.ends.map(key);
            let bent = |n: &Wire| match (w.mid, n.mid) { (None, None) => true, (Some(a), Some(b)) => away(a, b) < 1e-3, _ => false };
            self.here(&w.layer, p).into_iter().map(|n| &self.wires[n]).any(|n| n.new && n.width > w.width - 1e-6 && bent(n) && [[p, q], [q, p]].contains(&n.ends.map(key)))
        };
        gone.iter().filter(|&&i| !under(&self.wires[i])).any(|&i| {
            let (w, line) = (&self.wires[i], self.wires[i].line());
            let on = |l: &Land| l.layers.is_empty() || l.layers.contains(&w.layer);
            let kept = |p: XY| [a, b].contains(&key(p));
            self.wires.iter().enumerate().any(|(j, o)| {
                // A little more than touching, for curves drawn as straight pieces.
                let near = (w.width + o.width) / 2. + 0.005;
                !o.new && !gone.contains(&j) && !self.out.contains(&j) && o.layer == w.layer && !o.ends.iter().any(|&p| kept(p)) && {
                    let other = o.line();
                    line.windows(2).any(|s| other.windows(2).any(|t| apart([s[0], s[1]], [t[0], t[1]]) < near))
                }
            }) || self.lands.iter().any(|l| {
                let (r, [x, y, u, v]) = ((w.width * 5e5) as i64, l.area);
                on(l) && !kept(l.at) && line.windows(2).any(|s| crosses([x - r, y - r, u + r, v + r], s[0], s[1]))
            })
        })
    }
}
/// How far two straight runs are from each other.
fn apart(s: [XY; 2], t: [XY; 2]) -> f64 {
    let side = |a: XY, b: XY, p: XY| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    if side(s[0], s[1], t[0]) * side(s[0], s[1], t[1]) < 0. && side(t[0], t[1], s[0]) * side(t[0], t[1], s[1]) < 0. {
        return 0.;
    }
    let to = |p: XY, r: [XY; 2]| away(p, nearest(p, r[0], r[1]));
    to(s[0], t).min(to(s[1], t)).min(to(t[0], s)).min(to(t[1], s))
}
/// Whether the run from `a` to `b` meets this box, in nm.
fn crosses(area: [i64; 4], a: XY, b: XY) -> bool {
    let (mut from, mut to) = (0f64, 1f64);
    for i in 0..2 {
        let (low, high) = (area[i] as f64 / 1e6, area[i + 2] as f64 / 1e6);
        let d = b[i] - a[i];
        if d.abs() < 1e-12 {
            if a[i] < low || a[i] > high {
                return false;
            }
            continue;
        }
        let (s, t) = ((low - a[i]) / d, (high - a[i]) / d);
        (from, to) = (from.max(s.min(t)), to.min(s.max(t)));
    }
    from <= to
}

/// Which of the older tracks go.
pub(super) fn redundant(wires: &[Wire], lands: &[Land]) -> Vec<usize> {
    let mut net = Net::new(wires, lands);
    // What was drawn against what was there. Then lines that are partly both, as when a loose end was led on.
    // Not at once: a route over an older track makes a ring with it, which has no ends.
    for mixed in [false, true] {
        net.mixed = mixed;
        for i in (0..wires.len()).filter(|&i| wires[i].new) {
            let (points, on) = net.line(i);
            let (a, b) = (points[0], points[points.len() - 1]);
            if a == b {
                continue;
            }
            for k in net.here(&wires[i].layer, a) {
                let (points, older) = net.line(k);
                let place = |p: At| points.iter().position(|q| *q == p);
                let (Some(p), Some(q)) = (place(a), place(b)) else { continue };
                let gone = &older[p.min(q)..p.max(q)];
                // Never what was just drawn, nor what makes up the way that is to stay.
                if gone.iter().any(|&g| wires[g].new || wires[g].locked || on.contains(&g) || net.out.contains(&g)) || net.holds_more(gone, a, b) {
                    continue;
                }
                net.out.extend(gone);
            }
        }
    }
    let mut out: Vec<_> = net.out.into_iter().collect();
    out.sort_unstable();
    out
}

impl Doc {
    /// Take out of the board what the route in `batch` makes redundant.
    pub(in super::super) fn drop_loops(&self, net: &str, batch: &mut Batch) -> R<()> {
        let NetCopper { tracks, mut lands, .. } = self.copper_of(net)?;
        let gone: HashSet<_> = batch.gone.iter().map(|t| (t.uuid_hi, t.uuid_lo)).collect();
        let (mut wires, mut whose) = (vec![], vec![]);
        for (i, n) in batch.put.iter().enumerate() {
            if n.get("net").is_none_or(|n| n.arg(0) != net) {
                continue;
            }
            let known = |t: &Strip| self.uuid(t.id).is_ok_and(|u| n.get("uuid").is_some_and(|n| n.arg(0) == u));
            if n.key() == "via" {
                let (Some(at), Some(size)) = (n.xy("at"), n.get("size").and_then(|s| s.num(0))) else { continue };
                let ([x, y], r) = (at.map(|v| (v * 1e6).round() as i64), (size * 5e5) as i64);
                lands.push(Land { at, area: [x - r, y - r, x + r, y + r], layers: vec![] });
                continue;
            }
            let (Some(a), Some(b), Some(layer), Some(width)) = (n.xy("start"), n.xy("end"), n.get("layer"), n.get("width").and_then(|w| w.num(0))) else { continue };
            let new = batch.made.contains(&i) && !tracks.iter().any(known);
            wires.push(Wire { layer: layer.arg(0), ends: [a, b], mid: n.xy("mid").filter(|_| n.key() == "arc"), width, locked: n.get("locked").is_some_and(|l| l.arg(0) != "no"), new });
            whose.push(Err(i));
        }
        let put: HashSet<String> = batch.put.iter().filter_map(|n| Some(n.get("uuid")?.arg(0))).collect();
        for t in tracks {
            let raw = self.get(t.id)?;
            if gone.contains(&(raw.uuid_hi, raw.uuid_lo)) || put.contains(&self.uuid(t.id)?) {
                continue;
            }
            let locked = self.expression(raw)?.get("locked").is_some_and(|l| l.arg(0) != "no");
            wires.push(Wire { layer: t.layer, ends: t.ends, mid: t.mid, width: t.width, locked, new: false });
            whose.push(Ok(raw));
        }
        if redundant(&wires, &lands).is_empty() {
            return Ok(());
        }
        let id = |i: usize| match &whose[i] {
            Ok(raw) => Some((raw.uuid_hi, raw.uuid_lo)),
            Err(n) => batch.put[*n].get("uuid").and_then(|u| uuid_words(&u.arg(0))),
        };
        // What is generated, as a length-tuning pattern, counts as locked, as in KiCad.
        // Reading that takes the text of the board, so only when something would go.
        let fixed = self.generated()?;
        for (i, w) in wires.iter_mut().enumerate() {
            w.locked |= id(i).is_some_and(|k| fixed.contains(&k));
        }
        let out = redundant(&wires, &lands);
        let mut parts = vec![];
        for i in out {
            match whose[i] {
                Ok(raw) => batch.gone.push(raw),
                Err(n) => {
                    // The first part of a track that was cut has its UUID.
                    if let Some(raw) = id(i).and_then(|k| self.stable.get(&k)) {
                        batch.gone.push(self.get(*raw)?);
                    }
                    parts.push(n);
                }
            }
        }
        parts.sort_unstable();
        for n in parts.into_iter().rev() {
            batch.put.remove(n);
            batch.made.retain(|m| *m != n);
            batch.made.iter_mut().filter(|m| **m > n).for_each(|m| *m -= 1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wire(a: XY, b: XY, new: bool) -> Wire {
        Wire { layer: "F.Cu".into(), ends: [a, b], mid: None, width: 0.2, locked: false, new }
    }
    fn land(at: XY) -> Land {
        let [x, y] = at.map(|v| (v * 1e6) as i64);
        Land { at, area: [x - 300_000, y - 300_000, x + 300_000, y + 300_000], layers: vec![] }
    }
    /// Between two pads: an older track with a corner, then a new one that goes another way.
    fn detour() -> Vec<Wire> {
        vec![wire([0., 0.], [5., 5.], false), wire([10., 0.], [5., 5.], false), wire([0., 0.], [5., -5.], true), wire([5., -5.], [10., 0.], true)]
    }

    #[test]
    fn the_older_way_goes() {
        let pads = [land([0., 0.]), land([10., 0.])];
        assert_eq!(redundant(&detour(), &pads), [0, 1]);
        // Without pads it is one ring.
        assert_eq!(redundant(&detour(), &[]), [0, 1]);
    }
    #[test]
    fn the_same_again_leaves_one() {
        // Drawn over what is there, which was cut where the new one ends; the rest of it stays.
        let wires = [wire([2., 2.], [0., 0.], false), wire([0., 0.], [-6., 6.], false), wire([-6., 6.], [-7., 7.], false), wire([0., 0.], [-6., 6.], true)];
        assert_eq!(redundant(&wires, &[]), [1]);
    }
    #[test]
    fn the_same_corners_again_leave_one() {
        let run = |new| [wire([8., 8.], [10., 10.], new), wire([10., 10.], [20., 10.], new), wire([20., 10.], [21., 12.], new)];
        let wires: Vec<_> = run(false).into_iter().chain(run(true)).collect();
        assert_eq!(redundant(&wires, &[]), [0, 1, 2]);
    }
    #[test]
    fn a_loose_end_led_on_counts() {
        // The older stub from the first pad is part of the new way to the second.
        let wires = [wire([0., 0.], [3., -3.], false), wire([0., 0.], [5., 5.], false), wire([5., 5.], [10., 0.], false), wire([3., -3.], [10., 0.], true)];
        assert_eq!(redundant(&wires, &[land([0., 0.]), land([10., 0.])]), [1, 2]);
    }
    #[test]
    fn one_right_under_the_new_one_holds_nothing() {
        let branch = wire([5., -1.], [5., 5.], false);
        let wires = [wire([0., 0.], [10., 0.], false), branch, wire([10., 0.], [0., 0.], true)];
        assert_eq!(redundant(&wires, &[]), [0]);
        // A thinner one might not reach what the old one touched.
        let mut thin = wires;
        thin[2].width = 0.1;
        assert!(redundant(&thin, &[]).is_empty());
    }
    #[test]
    fn what_holds_something_stays() {
        let pads = || vec![land([0., 0.]), land([10., 0.])];
        let mut branch = detour();
        branch.push(wire([2.5, 2.5], [2.5, 8.], false));
        assert!(redundant(&branch, &pads()).is_empty(), "a track ends on the middle of it");
        // Neither end of these is on the line: one goes across it, one runs into its edge.
        for from in [1.5, 2.7] {
            let mut across = detour();
            across.push(wire([2.5, from], [2.5, 8.], false));
            assert!(redundant(&across, &pads()).is_empty(), "a track from {from} touches it");
        }
        // In the box of a round pad at the end, but not on its copper.
        let mut corner = detour();
        corner.push(wire([0.295, 0.295], [0.295, 2.], false));
        assert!(redundant(&corner, &pads()).is_empty(), "only the old track joins it to the pad");
        // One that ends right where the route does holds nothing back.
        let mut joined = detour();
        joined.push(wire([0., 0.], [0., 8.], false));
        assert_eq!(redundant(&joined, &pads()), [0, 1]);
        let mut on_the_way = pads();
        on_the_way.push(land([7.5, 2.5]));
        assert!(redundant(&detour(), &on_the_way).is_empty(), "a pad lies on it");
        let mut locked = detour();
        locked[0].locked = true;
        assert!(redundant(&locked, &pads()).is_empty(), "part of it is locked");
        let mut other = detour();
        (other[0].layer, other[1].layer) = ("B.Cu".into(), "B.Cu".into());
        assert!(redundant(&other, &pads()).is_empty(), "it is on another layer");
        // A corner where a third track leaves.
        let mut fork = detour();
        fork.push(wire([5., 5.], [5., 9.], false));
        assert!(redundant(&fork, &pads()).is_empty());
    }
}
