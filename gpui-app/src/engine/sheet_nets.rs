//! Which net each wire, junction and label of a schematic is on, in the copy of the sheet shown.
use super::*;
use crate::editors::{schematic_review::SheetConnectivity, sexpr::Sexpr};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct SheetNets {
    /// The revision and the copy these were read for, and the sheets of the project as they were.
    key: Option<(u64, Option<(String, String)>, Vec<Option<Stamp>>)>,
    of: HashMap<u64, String>,
    items: BTreeMap<String, Vec<u64>>,
    /// How many pins of parts on this sheet each has.
    pins: HashMap<String, usize>,
}

/// Every symbol as it is in one copy only, so that a wire has one net and not one for each copy.
fn only_this_copy(tree: &mut Sexpr, project: &str, here: Option<&str>) {
    for symbol in tree.items_mut().iter_mut().filter(|n| n.key() == "symbol") {
        let Some(own) = instances::reference(symbol, project, here) else { continue };
        symbol.items_mut().retain(|n| n.key() != "instances");
        let field = symbol.items_mut().iter_mut().find(|n| n.key() == "property" && n.arg(0) == "Reference");
        if let Some(value) = field.and_then(|f| f.items_mut().get_mut(2)) {
            *value = sexpr::quote(&own);
        }
    }
}

/// The nets in a bus: `D[0..3]`, `{SCL SDA}`, `USB{DP DM}` (its nets are `USB.DP` and `USB.DM`) or
/// a group with an alias in it. Any other name has none.
pub(crate) fn members(bus: &str, aliases: &HashMap<String, Vec<String>>) -> Vec<String> {
    fn group(bus: &str) -> Option<(&str, &str)> {
        let (prefix, inside) = bus.trim().split_once('{')?;
        if prefix.ends_with(['~', '^', '_']) {
            return None;
        }
        Some((prefix.trim().trim_end_matches([':', '.']), inside.strip_suffix('}')?))
    }

    // A member of a bus alias can itself be a vector or another group.
    // Bound both nesting and total work, including empty or cyclic groups.
    fn expand(bus: &str, aliases: &HashMap<String, Vec<String>>, depth: usize, budget: &mut usize) -> Option<Vec<String>> {
        if depth > 32 {
            return None;
        }
        *budget = budget.checked_sub(1)?;
        let Some((prefix, inside)) = group(bus) else {
            let names = vector(bus).unwrap_or_else(|| vec![bus.to_owned()]);
            *budget = budget.checked_sub(names.len())?;
            return Some(names);
        };
        let mut out = Vec::new();
        for name in inside.split_whitespace() {
            if let Some(names) = aliases.get(name) {
                for member in names {
                    out.extend(expand(member, aliases, depth + 1, budget)?);
                }
            } else {
                out.extend(expand(name, aliases, depth + 1, budget)?);
            }
        }
        if !prefix.is_empty() {
            for net in &mut out {
                *net = format!("{prefix}.{net}");
            }
        }
        Some(out)
    }
    if group(bus).is_none() {
        return vector(bus).unwrap_or_default();
    }
    expand(bus, aliases, 0, &mut 65536).unwrap_or_default()
}

#[test]
fn nested_bus_aliases_and_cycles() {
    let aliases = HashMap::from([
        ("DATA".into(), vec!["D[0..1]".into(), "CK".into()]),
        ("LINK".into(), vec!["{DATA}".into(), "EN".into()]),
        ("LOOP".into(), vec!["{LOOP}".into()]),
    ]);
    assert_eq!(members("PORT:{LINK}", &aliases), ["PORT.D0", "PORT.D1", "PORT.CK", "PORT.EN"]);
    assert!(members("{LOOP}", &aliases).is_empty());
}

fn vector(name: &str) -> Option<Vec<String>> {
    let (prefix, range) = name.split_once('[')?;
    let (range, suffix) = range.split_once(']')?;
    let (a, b) = range.split_once("..")?;
    let (a, b): (u32, u32) = (a.parse().ok()?, b.parse().ok()?);
    // More than any real bus: a mistyped number is not worth filling the memory for.
    (a.abs_diff(b) < 4096).then(|| (a.min(b)..=a.max(b)).map(|n| format!("{prefix}{n}{suffix}")).collect())
}

/// What the project calls its nets, and the name of this copy of the sheet as it stands in them.
#[derive(Default)]
struct Project {
    nets: HashSet<String>,
    sheet: Option<String>,
    /// The nets that go into a sheet on this one as part of a bus, with that sheet's name.
    in_buses: HashMap<String, Vec<String>>,
}
impl Project {
    fn new(netlist: &Sexpr, tree: &Sexpr, here: Option<&str>) -> Self {
        let nets = netlist.get("nets").into_iter().flat_map(|n| n.all("net"));
        // Without the root's UUID, which the netlist leaves out.
        let place = here.map(|h| h.trim_matches('/').split_once('/').map_or("", |(_, inside)| inside));
        let paths = netlist.get("components").into_iter().flat_map(|c| c.all("comp")).filter_map(|c| c.get("sheetpath"));
        let named = |p: &Sexpr, key: &str| p.get(key).map(|n| n.arg(0)).unwrap_or_default();
        let sheet = match place {
            Some("") => Some("/".into()),
            Some(place) => paths.into_iter().find(|p| named(p, "tstamps").trim_matches('/') == place).map(|p| named(p, "names")),
            None => None,
        };
        let texts = |n: &Sexpr| n.items().iter().skip(1).map(Sexpr::text).collect::<Vec<_>>();
        let aliases = tree.all("bus_alias").filter_map(|a| Some((a.arg(0), texts(a.get("members")?)))).collect();
        let mut in_buses: HashMap<String, Vec<String>> = HashMap::new();
        for inner in tree.all("sheet") {
            let Some(name) = inner.all("property").find(|p| p.arg(0) == "Sheetname").map(|p| p.arg(1)) else { continue };
            for net in inner.all("pin").flat_map(|p| members(&p.arg(0), &aliases)) {
                in_buses.entry(net).or_default().push(name.clone());
            }
        }
        Self { in_buses, nets: nets.filter_map(|n| n.get("name")).map(|n| n.arg(0)).collect(), sheet }
    }
    /// The net meant by a label or sheet pin that leads to no part on this sheet.
    fn meant(&self, name: &str) -> Option<String> {
        let within = |name: &str| self.sheet.as_ref().map(|s| format!("{}/{name}", s.trim_end_matches('/')));
        if let Some(net) = within(name).into_iter().chain([name.to_owned()]).find(|n| self.nets.contains(n)) {
            return Some(net);
        }
        // KiCad may name it after a sheet that it goes into in a bus. Two such names would be a guess.
        let inner = self.in_buses.get(name).into_iter().flatten().filter_map(|sheet| within(&format!("{sheet}/{name}")));
        let found: HashSet<String> = inner.filter(|n| self.nets.contains(n)).collect();
        if found.len() == 1 { found.into_iter().next() } else { None }
    }
}

/// The one net of each item. An item is under its label's name too, which on a sheet inside is not
/// the name the project gives the net. A bus is on none.
fn one_each<'a>(sheet: &'a SheetConnectivity, project: Option<&Project>) -> HashMap<&'a str, String> {
    let mut names: HashMap<&str, Vec<&str>> = HashMap::new();
    for (name, uuids) in &sheet.net_uuids {
        for uuid in uuids {
            names.entry(uuid).or_default().push(name);
        }
    }
    let by_part = |names: &[&str]| -> Option<String> {
        let of = names.iter().filter_map(|n| sheet.project_names.get(*n)).flatten();
        of.into_iter().find(|n| names.contains(&n.as_str())).cloned()
    };
    let one = |all: Vec<&str>| {
        let Some(project) = project else { return all.first().map(|n| (*n).to_owned()) };
        by_part(&all).or_else(|| {
            // A label of this sheet comes before the pins of the sheets inside it.
            let (pins, labels): (Vec<&str>, Vec<&str>) = all.iter().partition(|n| n.starts_with('/'));
            labels.iter().chain(&pins).find_map(|n| project.meant(n))
        })
    };
    names.into_iter().filter_map(|(uuid, all)| Some((uuid, one(all)?))).collect()
}

impl Doc {
    fn sheet_nets(&mut self) -> R<&SheetNets> {
        let file = self.folder.join(format!("{}.kicad_sch", self.project));
        let stamps = |dir: Option<&Path>| -> Vec<Option<Stamp>> {
            let files = dir.and_then(|d| d.read_dir().ok()).into_iter().flatten().flatten().map(|f| f.path());
            let mut files: Vec<_> = files.filter(|p| p.extension().is_some_and(|e| e == "kicad_sch")).collect();
            files.sort();
            files.iter().map(|p| Stamp::of(p)).collect()
        };
        // Names come through the other sheets, which are read from disk.
        let mut around = stamps(Some(&self.folder));
        around.extend(stamps(self.folder.parent()));
        let key = Some((self.rev, self.here.clone(), around));
        if self.sheet_nets.key != key {
            let (file, mut tree, netlist) = review::schematic_netlist(self, file)?;
            let (project, here) = self.copy();
            only_this_copy(&mut tree, project, here);
            let known = netlist.as_ref().map(|n| Project::new(n, &tree, here));
            let name = self.project.clone();
            let sheet = SheetConnectivity::with_netlist(file, name, &tree, netlist.as_ref())?;
            let mut found = SheetNets { key, ..Default::default() };
            for (uuid, net) in one_each(&sheet, known.as_ref()) {
                let Some(id) = uuid_words(uuid).and_then(|k| self.stable.get(&k)).copied() else { continue };
                // A sheet's frame touches as many nets as it has pins.
                if self.get(id).is_ok_and(|t| t.kind != KB_ITEM_SHEET) {
                    found.of.insert(id, net.to_owned());
                    found.items.entry(net.to_owned()).or_default().push(id);
                }
            }
            for net in found.items.keys() {
                found.pins.insert(net.clone(), sheet.net_symbols.get(net).map_or(0, Vec::len));
            }
            self.sheet_nets = found;
        }
        Ok(&self.sheet_nets)
    }
    pub(super) fn sheet_net(&mut self, id: u64) -> R<Option<String>> {
        Ok(self.sheet_nets()?.of.get(&id).cloned())
    }
    /// Every item that is on a net, with the net's name.
    pub(super) fn sheet_items(&mut self) -> R<Vec<(u64, String)>> {
        Ok(self.sheet_nets()?.of.iter().map(|(&id, net)| (id, net.clone())).collect())
    }
    pub(super) fn sheet_net_items(&mut self, net: &str) -> R<Vec<u64>> {
        Ok(self.sheet_nets()?.items.get(net).cloned().unwrap_or_default())
    }
    pub(super) fn sheet_net_list(&mut self) -> R<Vec<(String, usize)>> {
        let nets = self.sheet_nets()?;
        Ok(nets.items.keys().map(|n| (n.clone(), nets.pins.get(n).copied().unwrap_or(0))).collect())
    }
}

#[cfg(test)]
#[path = "sheet_nets_tests.rs"]
mod tests;
