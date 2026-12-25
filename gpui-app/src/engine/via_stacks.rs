//! Microvia stacks on a board: making one, taking one apart from its text, finding room for one,
//! and keeping what is generated in step with its vias and tracks, length-tuning patterns too. The stack itself is in `editors/via_stacks.rs`.
use super::board_edits::identity;
use super::routing::place;
use super::*;
use crate::editors::sexpr::{self, Sexpr, atom, num, quote};
use crate::editors::library::uuid;
use crate::editors::tools::Span;
use crate::editors::via_stacks::{Stack, TYPE};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

type Key = (u64, u64);

/// The stacks of the board. The engine does not list what is generated, but gives it by its UUID:
/// those in the file are looked for beside opening it, and what is made here is added.
#[derive(Default)]
struct Known {
    reading: Option<std::thread::JoinHandle<Vec<Key>>>,
    keys: BTreeSet<Key>,
}
#[derive(Default)]
pub(super) struct Stacks {
    /// All views of the board have these in common.
    known: Arc<Mutex<Known>>,
    /// Which stack a via or track belongs to, as of a revision.
    now: RefCell<Option<(u64, HashMap<Key, Key>)>>,
    /// The same for length-tuning patterns, which are only asked for when something changes.
    tuned: RefCell<Option<(u64, HashMap<Key, Key>)>>,
}
impl Stacks {
    pub(super) fn of_file(path: &Path) -> Self {
        let path = path.to_owned();
        let scan = move || {
            let Ok(bytes) = fs::read(path) else { return vec![] };
            let text = String::from_utf8_lossy(&bytes);
            router_drag::made_items(&text).iter().filter(|n| Stack::read(n).is_some() || is_tuning(n)).filter_map(key_of).collect()
        };
        let reading = std::thread::Builder::new().name("stacks".into()).spawn(scan).ok();
        Self { known: Arc::new(Mutex::new(Known { reading, ..Known::default() })), ..Self::default() }
    }
    /// For another view of the same board.
    pub(super) fn beside(&self) -> Self {
        Self { known: self.known.clone(), ..Self::default() }
    }
    fn known(&self) -> std::sync::MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Something generated was written.
    pub(super) fn wrote(&self, n: &Sexpr) {
        if n.key() == "generated" && let Some(key) = key_of(n) {
            self.known().keys.insert(key);
        }
    }
}

fn key_of(n: &Sexpr) -> Option<Key> {
    identity(n).and_then(|u| uuid_words(&u.arg(0)))
}
fn is_tuning(n: &Sexpr) -> bool {
    n.key() == "generated" && n.get("type").is_some_and(|t| t.arg(0) == "tuning_pattern")
}
/// What is generated, once its points are on the other side: its layers, and where a tuning pattern begins.
fn turn_over(n: &mut Sexpr, copper: usize) {
    board_edits::flip_layers(n, copper);
    for key in ["start_layer", "end_layer"] {
        if let Some(l) = n.get_mut(key) {
            *l = sexpr::list(key, [quote(&board_edits::other_side(&l.arg(0), copper))]);
        }
    }
    // As in KiCad, which takes it from the line, also where the file said something else.
    let line = n.get("base_line").and_then(|l| l.get("pts")).map(|p| p.items()[1..].to_vec()).unwrap_or_default();
    // A curve in the line stands there with its own ends.
    let point = |n: &Sexpr, end: &str| if n.key() == "arc" { n.xy(end) } else { n.xy("xy").or_else(|| Some([n.num(0)?, n.num(1)?])) };
    let ends = line.first().and_then(|a| point(a, "start")).zip(line.last().and_then(|b| point(b, "end")));
    if let Some((a, b)) = ends {
        n.set(sexpr::list("origin", [place("xy", a)]));
        n.set(sexpr::list("end", [place("xy", b)]));
    }
    // As in KiCad, for which all but `right` comes out as `right`.
    if let Some(side) = n.get_mut("initial_side") {
        *side = sexpr::list("initial_side", [quote(if side.arg(0) == "right" { "left" } else { "right" })]);
    }
}
pub(super) fn members(n: &Sexpr) -> Vec<Key> {
    n.get("members").into_iter().flat_map(|m| (1..m.items().len()).map(|i| m.arg(i - 1))).filter_map(|u| uuid_words(&u)).collect()
}
fn yes(n: &Sexpr, key: &str) -> bool {
    n.get(key).is_some_and(|v| v.arg(0) == "yes")
}

/// A stack of the board with what the app needs to change it.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub uuid: String,
    pub stack: Stack,
    pub net: String,
    pub locked: bool,
}
/// Where a stack starts: on what net, its place, and the sizes the net's class gives.
#[derive(Clone, Debug, PartialEq)]
pub struct Footing {
    pub at: XY,
    pub net: String,
    /// How many vias it has.
    pub steps: usize,
    pub micro: Option<(f64, f64)>,
}

impl Doc {
    /// The stack that each via and track belongs to.
    fn stacks(&self) -> R<std::cell::Ref<'_, HashMap<Key, Key>>> {
        self.belongs(&self.stacks.now, |n| Stack::read(n).is_some())
    }
    /// The length-tuning pattern that each track belongs to.
    fn tunings(&self) -> R<std::cell::Ref<'_, HashMap<Key, Key>>> {
        self.belongs(&self.stacks.tuned, is_tuning)
    }
    fn belongs<'a>(&self, now: &'a RefCell<Option<(u64, HashMap<Key, Key>)>>, wanted: fn(&Sexpr) -> bool) -> R<std::cell::Ref<'a, HashMap<Key, Key>>> {
        let fresh = now.borrow().as_ref().is_some_and(|n| n.0 == self.rev);
        if !fresh {
            let mut all = HashMap::new();
            let owners: Vec<Key> = {
                let mut known = self.stacks.known();
                if let Some(reading) = known.reading.take() {
                    known.keys.extend(reading.join().unwrap_or_default());
                }
                known.keys.iter().copied().collect()
            };
            for owner in owners {
                // One that was deleted may come back with undo.
                let Some(n) = self.made_node(owner).filter(wanted) else { continue };
                all.extend(members(&n).into_iter().map(|m| (m, owner)));
            }
            *now.borrow_mut() = Some((self.rev, all));
        }
        Ok(std::cell::Ref::map(now.borrow(), |n| &n.as_ref().expect("just made").1))
    }
    pub(super) fn made_node(&self, (uuid_hi, uuid_lo): Key) -> Option<Sexpr> {
        self.expression(Raw { uuid_hi, uuid_lo, ..Raw::default() }).ok().filter(|n| n.key() == "generated")
    }
    fn stack_node(&self, key: Key) -> Option<Sexpr> {
        self.made_node(key).filter(|n| Stack::read(n).is_some())
    }
    /// The UUID of one that is generated, which has an id only once it was asked for.
    fn key_known(&self, id: u64) -> Option<Key> {
        self.key(id).filter(|k| self.stacks.known().keys.contains(k))
    }
    /// These with the members of the groups, stacks and tuning patterns among them in the place of those.
    pub(super) fn drawn_items(&self, ids: &[u64]) -> R<Vec<u64>> {
        let mut out: Vec<u64> = vec![];
        for id in self.groups.leaves(ids) {
            let all = match self.key_known(id).and_then(|k| self.made_node(k)) {
                Some(n) => members(&n).iter().filter_map(|k| self.stable.get(k).copied()).filter(|id| self.index.contains_key(id)).collect(),
                None => vec![id],
            };
            all.into_iter().for_each(|id| if !out.contains(&id) { out.push(id) });
        }
        Ok(out)
    }
    fn key(&self, id: u64) -> Option<Key> {
        self.get(id).ok().map(|t| (t.uuid_hi, t.uuid_lo))
    }
    /// These with the rest of every stack and tuning pattern that one of them belongs to.
    pub(super) fn whole_stacks(&self, ids: &[u64]) -> R<Vec<u64>> {
        if self.kind != KB_DOC_BOARD {
            return Ok(ids.to_vec());
        }
        let mut out = ids.to_vec();
        let mut has: HashSet<u64> = ids.iter().copied().collect();
        for (_, n) in self.made_of(ids, true)? {
            out.extend(members(&n).iter().filter_map(|k| self.stable.get(k)).filter(|id| self.index.contains_key(id) && has.insert(**id)));
        }
        Ok(out)
    }
    /// The tracks among these whose tuning pattern is here as a whole, which keeps its shape.
    pub(super) fn whole_tunings(&self, ids: &[u64]) -> R<HashSet<u64>> {
        let all = self.owners_of(&*self.tunings()?, ids, false)?;
        Ok(all.iter().flat_map(|(_, n)| members(n)).filter_map(|k| self.stable.get(&k).copied()).collect())
    }
    /// The stacks that all of their vias and tracks move with, or, when `any`, that lose some.
    fn stacks_of(&self, ids: &[u64], any: bool) -> R<Vec<(Key, Sexpr)>> {
        self.owners_of(&*self.stacks()?, ids, any)
    }
    /// The same with the length-tuning patterns.
    fn made_of(&self, ids: &[u64], any: bool) -> R<Vec<(Key, Sexpr)>> {
        let mut all = self.stacks_of(ids, any)?;
        all.extend(self.owners_of(&*self.tunings()?, ids, any)?);
        Ok(all)
    }
    fn owners_of(&self, stacks: &HashMap<Key, Key>, ids: &[u64], any: bool) -> R<Vec<(Key, Sexpr)>> {
        if stacks.is_empty() {
            return Ok(vec![]);
        }
        let mut count: BTreeMap<Key, usize> = BTreeMap::new();
        for owner in ids.iter().filter_map(|id| stacks.get(&self.key(*id)?)) {
            *count.entry(*owner).or_default() += 1;
        }
        let whole = |(owner, n): (Key, usize)| Some((owner, self.made_node(owner)?)).filter(|(_, s)| any || members(s).len() == n);
        Ok(count.into_iter().filter_map(whole).collect())
    }
    /// The generated items of stacks and tuning patterns that move as `to` does, to be written with their vias.
    pub(super) fn stacks_moved(&self, ids: &[u64], to: &dyn Fn(XY) -> XY) -> R<Vec<Sexpr>> {
        if self.kind != KB_DOC_BOARD {
            return Ok(vec![]);
        }
        let mut all = self.made_of(ids, false)?;
        all.iter_mut().for_each(|(_, n)| board_edits::move_to(n, to));
        Ok(all.into_iter().map(|s| s.1).collect())
    }
    /// The same turned over with the board, which `over` does to points.
    pub(super) fn stacks_flipped(&self, ids: &[u64], over: &dyn Fn(XY) -> XY, copper: usize) -> R<Vec<Sexpr>> {
        let mut all = self.stacks_moved(ids, over)?;
        all.iter_mut().for_each(|n| turn_over(n, copper));
        Ok(all)
    }
    /// Stacks go with the first of their vias, and tuning patterns with the first of their tracks. What is left of one is plain copper.
    pub(super) fn stacks_deleted(&mut self, ids: &[u64]) -> R<Vec<u64>> {
        let gone: Vec<Key> = self.made_of(ids, true)?.into_iter().map(|s| s.0).collect();
        // A cut names them itself.
        Ok(gone.into_iter().map(|k| self.known(k)).filter(|id| !ids.contains(id)).collect())
    }
    /// Copies of stacks for copies of their vias: `new` gives the UUID of each copy by that of the original.
    pub(super) fn stacks_copied(&self, ids: &[u64], new: &HashMap<Key, String>, to: &dyn Fn(XY) -> XY) -> R<Vec<Sexpr>> {
        let mut all = self.stacks_moved(ids, to)?;
        for n in &mut all {
            let own: Vec<Sexpr> = members(n).iter().filter_map(|m| new.get(m)).map(|u| quote(u)).collect();
            n.set(sexpr::list("members", own));
            super::placement::renew(n);
        }
        Ok(all)
    }

    pub(super) fn in_made_stack(&self, t: Raw) -> R<bool> {
        Ok(self.stacks()?.contains_key(&(t.uuid_hi, t.uuid_lo)))
    }
    /// When these are one stack and nothing else, its via nearest to `at`, which the others follow.
    pub(super) fn stack_grip(&self, ids: &[u64], at: XY) -> R<Option<u64>> {
        if self.stacks_of(ids, false)?.len() != 1 || self.whole_stacks(&ids[..1])?.len() != ids.len() {
            return Ok(None);
        }
        let far = |id: &u64| self.get(*id).ok().filter(|t| t.kind == KB_ITEM_VIA).map(|t| ((mm(t.at_x) - at[0]).hypot(mm(t.at_y) - at[1]), *id));
        Ok(ids.iter().filter_map(far).min_by(|a, b| a.0.total_cmp(&b.0)).map(|f| f.1))
    }
    /// The stack that these belong to.
    pub(super) fn stack_at(&self, ids: &[u64]) -> R<Option<Placed>> {
        let Some((_, n)) = self.stacks_of(ids, true)?.into_iter().next() else { return Ok(None) };
        let of = members(&n);
        let via = self.items.iter().find(|t| t.kind == KB_ITEM_VIA && of.contains(&(t.uuid_hi, t.uuid_lo)));
        let net = via.map(|t| self.text_at(t.net_off, t.net_len)).transpose()?.unwrap_or_default().to_owned();
        Ok(Some(Placed { uuid: identity(&n).map(|u| u.arg(0)).unwrap_or_default(), stack: Stack::read(&n).ok_or("Unreadable stack")?, net, locked: yes(&n, "locked") }))
    }

    /// From its first layer to its last.
    fn stack_layers(&self, stack: &Stack) -> R<Vec<String>> {
        let span = Span { ends: stack.ends.clone(), micro: true, size: 0., drill: 0., stack: None };
        let mut all: Vec<String> = self.spanned(&span)?.iter().map(|l| l.1.to_owned()).collect();
        if all[0] != stack.ends[0] {
            all.reverse();
        }
        Ok(all)
    }
    fn board_file(&self) -> PathBuf {
        self.folder.join(format!("{}.kicad_pcb", self.project))
    }
    /// What a stack put down at `at` starts on: the pad, track, via or fill there, on the layers it joins.
    pub(super) fn stack_footing(&mut self, stack: &Stack, at: XY, grid: XY, reach: f64) -> R<Footing> {
        let layers = self.stack_layers(stack)?;
        let mut found = None;
        for layer in &layers {
            found = self.joint(at, Some(grid), Some(layer), reach, None)?;
            if found.is_some() {
                break;
            }
        }
        let (net, at) = match found {
            Some((net, at, _)) => (net, at),
            None => (self.poured(grid, &layers)?.unwrap_or_default(), grid),
        };
        let path = self.board_file();
        self.load_rules(&path, &net)?;
        let micro = self.net_sizes(&path, std::iter::once(net.clone()).collect())?.remove(&net).and_then(|s| s.micro);
        Ok(Footing { at, net, steps: layers.len() - 1, micro })
    }
    /// The net of the fill here, on the first of these layers that has one.
    fn poured(&self, at: XY, layers: &[String]) -> R<Option<String>> {
        for name in layers {
            let id = self.layers.iter().find(|l| l.name == *name).map(|l| l.id).ok_or("Unknown layer")?;
            let hits = read(16, |p, n, want| unsafe { api().kb_hit_test(self.h, units(at[0]).unwrap_or(0), units(at[1]).unwrap_or(0), 0, &id, 1, p, n, want) })?;
            for i in hits {
                let t = self.items[i as usize];
                if t.kind == KB_ITEM_ZONE && t.net_len > 0 {
                    return Ok(Some(self.text_at(t.net_off, t.net_len)?.to_owned()));
                }
            }
        }
        Ok(None)
    }

    /// The width of the tracks between staggered vias: the net's, and no less than the board allows.
    fn stack_track(&mut self, net: &str) -> R<f64> {
        let path = self.board_file();
        let own = self.net_sizes(&path, std::iter::once(net.to_owned()).collect())?.remove(net).and_then(|s| s.width);
        let project: Value = serde_json::from_str(self.rules.texts().0).unwrap_or(Value::Null);
        let least = project.pointer("/board/design_settings/rules/min_track_width").and_then(Value::as_f64).unwrap_or(0.);
        Ok(own.unwrap_or(0.2).max(least))
    }
    fn stack_size(&mut self, stack: &Stack, net: &str) -> R<[f64; 2]> {
        if !stack.by_class {
            return Ok([stack.size, stack.drill]);
        }
        let path = self.board_file();
        let class = self.net_sizes(&path, std::iter::once(net.to_owned()).collect())?.remove(net).and_then(|s| s.micro);
        class.map(|(size, drill)| [size, drill]).ok_or_else(|| "The net's class has no size for micro vias".into())
    }
    /// Whether its vias up to the one at `steps` have room, with the tracks between them.
    pub(super) fn stack_fits(&mut self, net: &str, stack: &Stack, steps: usize) -> R<bool> {
        let layers = self.stack_layers(stack)?;
        let [size, drill] = self.stack_size(stack, net)?;
        let steps = steps.min(layers.len() - 1);
        if !stack.staggered {
            return self.span_fits(net, stack.hop(0), &Span { ends: stack.ends.clone(), micro: true, size, drill, stack: None });
        }
        for i in 0..steps {
            let span = Span { ends: [layers[i].clone(), layers[i + 1].clone()], micro: true, size, drill, stack: None };
            if !self.span_fits(net, stack.hop(i), &span)? {
                return Ok(false);
            }
        }
        let width = self.stack_track(net)?;
        for i in 1..steps {
            let run = self.legs(&[stack.hop(i - 1), stack.hop(i)], width, self.mask(&layers[i])?)?;
            if !self.clear(net, &run, 0.)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Its vias, the tracks between them, and last the item that holds them together. `was`: the stack
    /// that it takes the place of, whose items it goes on with where the steps are the same.
    pub(super) fn stack_nodes(&mut self, stack: &Stack, net: &str, was: Option<&str>, locked: bool) -> R<(Vec<Sexpr>, Vec<Raw>)> {
        self.named_nets()?;
        let layers = self.stack_layers(stack)?;
        let steps = layers.len() - 1;
        let [size, drill] = self.stack_size(stack, net)?;
        let mut whole = Stack { hops: if stack.staggered { (0..steps).map(|i| stack.hop(i)).collect() } else { vec![stack.hop(0)] }, ..stack.clone() };
        if stack.by_class {
            (whole.size, whole.drill) = (size, drill);
        }
        whole.check()?;
        let old: Vec<(Raw, Sexpr)> = match was {
            Some(uuid) => {
                let owner = uuid_words(uuid).and_then(|k| self.stack_node(k)).ok_or("The stack is gone")?;
                members(&owner).iter().filter_map(|k| self.stable.get(k)).map(|id| self.get(*id).and_then(|t| Ok((t, self.expression(t)?)))).collect::<R<_>>()?
            }
            None => vec![],
        };
        let step = |n: &Sexpr| match n.key() {
            "via" => n.get("layers").map(|l| (true, [l.arg(0), l.arg(1)])),
            _ => exposed::copper(n).map(|l| (false, [l, String::new()])),
        };
        let reused = |new: &(bool, [String; 2])| old.iter().find(|(_, n)| step(n).as_ref() == Some(new)).and_then(|(_, n)| identity(n)).map(|u| u.arg(0));
        let id = |new: Option<String>| sexpr::list("uuid", [quote(&new.unwrap_or_else(|| uuid().text()))]);
        let said = |key: &str, on: bool| sexpr::list(key, [atom(if on { "yes" } else { "no" })]);
        let mut out = vec![];
        for i in 0..steps {
            let mut ends = [layers[i].clone(), layers[i + 1].clone()];
            ends.sort_by_key(|l| board_edits::depth(l));
            // Only a via that reaches the outside has a face to cap, and a cap needs a fill under it.
            let capped = stack.capped && ends.iter().any(|l| matches!(l.as_str(), "F.Cu" | "B.Cu"));
            let filled = !stack.staggered || stack.filled || capped;
            let same = reused(&(true, ends.clone()));
            let mut n = vec![atom("micro"), place("at", whole.hop(i)), sexpr::list("size", [num(size)]), sexpr::list("drill", [num(drill)]), sexpr::list("layers", ends.iter().map(|l| quote(l)))];
            n.extend(locked.then(|| said("locked", true)));
            n.extend([said("capping", capped), said("filling", filled), sexpr::list("net", [quote(net)]), id(same)]);
            out.push(sexpr::list("via", n));
        }
        if stack.staggered && steps > 1 {
            let width = self.stack_track(net)?;
            for i in 1..steps {
                let (a, b) = (whole.hop(i - 1), whole.hop(i));
                if a == b {
                    continue;
                }
                let same = reused(&(false, [layers[i].clone(), String::new()]));
                let mut n = vec![place("start", a), place("end", b), sexpr::list("width", [num(width)])];
                n.extend(locked.then(|| said("locked", true)));
                n.extend([sexpr::list("layer", [quote(&layers[i])]), sexpr::list("net", [quote(net)]), id(same)]);
                out.push(sexpr::list("segment", n));
            }
        }
        let names: Vec<String> = out.iter().filter_map(identity).map(|u| u.arg(0)).collect();
        let gone = old.into_iter().filter(|(_, n)| identity(n).is_some_and(|u| !names.contains(&u.arg(0)))).map(|o| o.0).collect();
        if stack.by_class {
            // The file keeps the size that is not in use.
            (whole.size, whole.drill) = (stack.size, stack.drill);
        }
        out.push(whole.node(&was.map_or_else(|| uuid().text(), str::to_owned), &names, locked));
        Ok((out, gone))
    }
    pub(super) fn put_stack(&mut self, stack: &Stack, net: &str, was: Option<&str>) -> R<Batch> {
        let locked = was.and_then(uuid_words).and_then(|k| self.stack_node(k)).is_some_and(|n| yes(&n, "locked"));
        let path = self.board_file();
        self.load_rules(&path, net)?;
        if was.is_none() && !self.stack_fits(net, stack, usize::MAX)? {
            return Err("There is no room for this stack here".into());
        }
        let (put, gone) = self.stack_nodes(stack, net, was, locked)?;
        Ok(Batch { made: (0..put.len() - 1).collect(), put, gone, ..Batch::default() })
    }

    /// One out of micro vias that are there already, as KiCad does it. Tracks that do not join two of
    /// them on a layer between stay as they are.
    pub(super) fn stack_from(&self, ids: &[u64]) -> R<Batch> {
        const NONE: &str = "A microvia stack needs two or more micro vias on the same net, each one layer deep, with no gap between them";
        let order: Vec<String> = {
            let ends = ["F.Cu", "B.Cu"].map(String::from);
            self.spanned(&Span { ends, micro: false, size: 0., drill: 0., stack: None })?.iter().map(|l| l.1.to_owned()).collect()
        };
        let made = self.stacks()?;
        let (mut hops, mut tracks) = (BTreeMap::new(), vec![]);
        for &id in ids {
            let n = self.expression(self.get(id)?)?;
            match n.key() {
                "via" if n.flag("micro") && !made.contains_key(&self.key(id).ok_or(NONE)?) => {
                    let of = |i| n.get("layers").and_then(|l| order.iter().position(|o| *o == l.arg(i)));
                    let (a, b) = of(0).zip(of(1)).ok_or(NONE)?;
                    if a.abs_diff(b) != 1 || hops.insert(a.min(b), n).is_some() {
                        return Err(NONE.into());
                    }
                }
                "segment" => tracks.push(n),
                _ => return Err(NONE.into()),
            }
        }
        let (Some((&first, top)), Some((&last, _))) = (hops.first_key_value(), hops.last_key_value()) else { return Err(NONE.into()) };
        let of = |n: &Sexpr, k: &str| n.get(k).map(|v| v.arg(0)).unwrap_or_default();
        let sizes = |n: &Sexpr| [n.get("size"), n.get("drill")].map(|v| v.and_then(|v| v.num(0)).unwrap_or(0.));
        if hops.len() < 2 || hops.len() != last - first + 1 || hops.values().any(|v| of(v, "net") != of(top, "net")) {
            return Err(NONE.into());
        }
        if hops.values().any(|v| sizes(v) != sizes(top)) {
            return Err("These micro vias have different sizes or holes. A microvia stack uses one size for all".into());
        }
        let at: Vec<XY> = hops.values().filter_map(|v| v.xy("at")).collect();
        let upright = at.iter().all(|p| *p == at[0]);
        let outside = |v: &&Sexpr| v.get("layers").is_some_and(|l| [0, 1].iter().any(|i| matches!(l.arg(*i).as_str(), "F.Cu" | "B.Cu")));
        let [size, drill] = sizes(top);
        let stack = Stack {
            ends: [order[first].clone(), order[last + 1].clone()],
            staggered: !upright,
            size,
            drill,
            filled: upright || yes(top, "filling"),
            capped: hops.values().filter(outside).any(|v| yes(v, "capping")),
            pitch: if upright { 0. } else { (((at[1][0] - at[0][0]).hypot(at[1][1] - at[0][1])) * 1e6).round() / 1e6 },
            hops: if upright { at[..1].to_vec() } else { at.clone() },
            ..Stack::default()
        };
        let joins = |t: &&Sexpr| {
            let (Some(a), Some(b)) = (t.xy("start"), t.xy("end")) else { return false };
            a != b && at.contains(&a) && at.contains(&b) && order[first + 1..=last].contains(&exposed::copper(t).unwrap_or_default()) && of(t, "net") == of(top, "net")
        };
        let names: Vec<String> = hops.values().chain(tracks.iter().filter(joins)).filter_map(identity).map(|u| u.arg(0)).collect();
        // Its items stay as they are, in hand.
        Ok(Batch { put: vec![stack.node(&uuid().text(), &names, false)], ..Batch::default() })
    }
}

#[cfg(test)]
#[path = "via_stacks_tests.rs"]
mod tests;
