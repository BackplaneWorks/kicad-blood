//! Which net each wire, junction and label of a schematic is on, in the copy of the sheet shown.
use super::*;
use crate::editors::{schematic_review::SheetConnectivity, sexpr::Sexpr};
use std::collections::HashSet;

#[path = "sheet_buses.rs"]
mod sheet_buses;

#[derive(Default)]
pub(super) struct SheetNets {
    /// The revision and the copy these were read for, and the sheets of the project as they were.
    key: Option<(u64, Option<(String, String)>, Vec<Option<Stamp>>)>,
    of: HashMap<u64, String>,
    items: BTreeMap<String, Vec<u64>>,
    /// How many pins of parts on this sheet each has.
    pins: HashMap<String, usize>,
    /// Each bus and its labels, with the nets in it.
    pub(super) buses: Vec<(Vec<u64>, Vec<String>)>,
    /// The nets in each of those as the sheet's labels have them.
    inside: Vec<Vec<String>>,
    /// Every net of the project.
    all: Vec<String>,
    /// What each of those is called, on its sheet and in the project.
    bus_names: Vec<[String; 2]>,
    /// Each bus entry with its net.
    pub(super) entries: Vec<(u64, String)>,
    /// The nets of each sheet pin, by UUID as it is no item of its own, and whether it is on a bus.
    pub(super) sheet_pins: HashMap<(u64, u64), (Vec<String>, bool)>,
    /// The classes that labels on this sheet give to nets.
    pub(super) flags: Vec<(String, String)>,
}

impl SheetNets {
    /// The nets in a bus, as a label on this sheet would name them.
    pub(super) fn inside(&self, bus: u64) -> Vec<String> {
        self.buses.iter().position(|b| b.0.contains(&bus)).map_or(vec![], |i| self.inside[i].clone())
    }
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

/// Every definition of a bus alias in the text of a sheet.
fn aliases_in(text: &str) -> Vec<Sexpr> {
    let one = |from: &str| {
        let (mut depth, mut quoted, mut escaped) = (0, false, false);
        for (i, c) in from.char_indices() {
            match c {
                _ if escaped => escaped = false,
                '\\' if quoted => escaped = true,
                '"' => quoted = !quoted,
                '(' if !quoted => depth += 1,
                ')' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        return sexpr::parse(&from[..=i]).ok();
                    }
                }
                _ => {}
            }
        }
        None
    };
    text.match_indices("(bus_alias ").filter_map(|(i, _)| one(&text[i..])).collect()
}

/// KiCad knows a bus alias on every sheet of a project, whichever sheet it is in.
fn borrow_aliases(tree: &mut Sexpr, folder: &Path) {
    let mut known: HashSet<String> = tree.all("bus_alias").map(|a| a.arg(0)).collect();
    let files = folder.read_dir().into_iter().flatten().flatten().map(|f| f.path());
    let mut files: Vec<_> = files.filter(|p| p.extension().is_some_and(|e| e == "kicad_sch")).collect();
    files.sort();
    for text in files.iter().filter_map(|p| fs::read_to_string(p).ok()) {
        for alias in aliases_in(&text) {
            if known.insert(alias.arg(0)) {
                tree.items_mut().push(alias);
            }
        }
    }
}

#[test]
fn aliases_are_found_in_a_sheet() {
    let found = aliases_in(r#"(kicad_sch (bus_alias "D)P" (members "A" "B\")")) (wire) (bus_alias "I2C" (members "SCL")))"#);
    assert_eq!(found.iter().map(|a| a.arg(0)).collect::<Vec<_>>(), ["D)P", "I2C"]);
    assert_eq!(found[0].get("members").unwrap().arg(0), "A");
}

/// Split a bus group's inner member list on whitespace or unquoted commas, honoring quoted
/// strings and backslash-escaped characters, and rejecting literal unformatted nested `{...}`.
fn split_bus_members(inside: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut brace_depth = 0usize;
    let mut chars = inside.chars();
    while let Some(c) = chars.next() {
        if in_quotes {
            match c {
                '\\' => cur.push(chars.next()?),
                '"' => in_quotes = false,
                _ => cur.push(c),
            }
            continue;
        }
        match c {
            '\\' => cur.push(chars.next().unwrap_or('\\')),
            '"' => in_quotes = true,
            '{' => {
                if brace_depth == 0 && !cur.ends_with(['~', '^', '_', '$']) {
                    return None;
                }
                brace_depth += 1;
                cur.push('{');
            }
            '}' => {
                brace_depth = brace_depth.checked_sub(1)?;
                cur.push('}');
            }
            ',' if brace_depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c if c.is_whitespace() && brace_depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if in_quotes || brace_depth != 0 {
        return None;
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    (!out.is_empty()).then_some(out)
}

/// Split a KiCad bus group (`PREFIX{MEMBERS}` or `{MEMBERS}`) into its prefix and member list,
/// ignoring markup braces (`~{...}`, `^{...}`, `_{...}`, `${...}`) in the prefix or at the end.
pub(super) fn bus_group(bus: &str) -> Option<(&str, &str)> {
    let trimmed = bus.trim();
    if !trimmed.ends_with('}') {
        return None;
    }
    let mut depth = 0usize;
    for (i, c) in trimmed.char_indices().rev() {
        match c {
            '}' => depth += 1,
            '{' => {
                depth -= 1;
                if depth == 0 {
                    let prefix = &trimmed[..i];
                    if prefix.ends_with(['~', '^', '_', '$']) {
                        return None;
                    }
                    let inside = &trimmed[i + 1..trimmed.len() - 1];
                    split_bus_members(inside)?;
                    return Some((prefix.trim().trim_end_matches([':', '.']), inside));
                }
            }
            _ => {}
        }
    }
    None
}

/// The nets in a bus: `D[0..3]`, `{SCL SDA}`, `USB{DP DM}` (its nets are `USB.DP` and `USB.DM`) or
/// a group with an alias in it. Any other name has none.
pub(crate) fn members(bus: &str, aliases: &HashMap<String, Vec<String>>) -> Vec<String> {
    // A member of a bus alias can itself be a vector or another group.
    // Bound both nesting and total work, including empty or cyclic groups.
    fn expand(bus: &str, aliases: &HashMap<String, Vec<String>>, depth: usize, budget: &mut usize) -> Option<Vec<String>> {
        if depth > 32 {
            return None;
        }
        *budget = budget.checked_sub(1)?;
        let Some((prefix, inside)) = bus_group(bus) else {
            let names = vector(bus).unwrap_or_else(|| vec![bus.to_owned()]);
            *budget = budget.checked_sub(names.len())?;
            return Some(names);
        };
        let mut out = Vec::new();
        for name in split_bus_members(inside)? {
            if let Some(names) = aliases.get(&name) {
                for member in names {
                    out.extend(expand(member, aliases, depth + 1, budget)?);
                }
            } else {
                out.extend(expand(&name, aliases, depth + 1, budget)?);
            }
        }
        if !prefix.is_empty() {
            for net in &mut out {
                *net = format!("{prefix}.{net}");
            }
        }
        Some(out)
    }
    if bus_group(bus).is_none() {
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

/// The pattern for all the nets of a bus.
fn of_bus(name: &str) -> String {
    if let Some((prefix, _)) = bus_group(name) {
        return format!("{prefix}.*");
    }
    match name.find('[') {
        Some(i) => format!("{}*", &name[..i]),
        None => name.to_owned(),
    }
}
#[test]
fn a_bus_has_one_pattern() {
    assert_eq!(
        ["/D[0..7]", "/a/USB{DP DM}", "/M.2/PCIe_{C1x1}{PCIe}", "/M.2/PCIe_{C1x1}.~{CLKREQ}", "/X"].map(of_bus),
        ["/D*", "/a/USB.*", "/M.2/PCIe_{C1x1}.*", "/M.2/PCIe_{C1x1}.~{CLKREQ}", "/X"]
    );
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
    pub(super) fn sheet_nets(&mut self) -> R<&SheetNets> {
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
            borrow_aliases(&mut tree, &self.folder);
            let known = netlist.as_ref().map(|n| Project::new(n, &tree, here));
            let name = self.project.clone();
            let sheet = SheetConnectivity::with_netlist(file, name, &tree, netlist.as_ref())?;
            let mut found = SheetNets { key, ..Default::default() };
            if let Some(nets) = netlist.as_ref().and_then(|n| n.get("nets")) {
                found.all = nets.all("net").filter_map(|n| n.get("name")).map(|n| n.arg(0)).filter(|n| !n.is_empty()).collect();
            }
            let ones = one_each(&sheet, known.as_ref());
            self.find_buses(&tree, &sheet, &ones, known.as_ref(), &mut found);
            for (uuid, net) in ones {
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
    pub(super) fn class_net(&mut self, id: u64) -> R<Option<String>> {
        let t = if pieces::is_pad(id) { self.raw(id)? } else { self.get(id)? };
        if self.kind != KB_DOC_SCHEMATIC {
            let net = matches!(t.kind, KB_ITEM_PAD | KB_ITEM_TRACK | KB_ITEM_VIA | KB_ITEM_ZONE | KB_ITEM_GRAPHIC).then(|| self.text_at(t.net_off, t.net_len)).transpose()?;
            return Ok(net.filter(|n| !n.is_empty()).map(str::to_owned));
        }
        if matches!(t.kind, KB_ITEM_SYMBOL | KB_ITEM_SHEET) {
            return Ok(None);
        }
        let nets = self.sheet_nets()?;
        if let Some(i) = nets.buses.iter().position(|b| b.0.contains(&id)) {
            return Ok(Some(of_bus(&nets.bus_names[i][0])));
        }
        if t.kind == KB_ITEM_SHEET_PIN {
            return Ok(nets.sheet_pins.get(&(t.uuid_hi, t.uuid_lo)).filter(|p| !p.1).and_then(|p| p.0.first().cloned()));
        }
        Ok(nets.of.get(&id).or_else(|| nets.entries.iter().find(|e| e.0 == id).map(|e| &e.1)).cloned())
    }
    pub(super) fn all_nets(&mut self) -> R<Vec<String>> {
        let mut out: Vec<String> = if self.kind == KB_DOC_SCHEMATIC {
            let nets = self.sheet_nets()?;
            nets.all.iter().chain(nets.items.keys()).cloned().collect()
        } else {
            self.items.iter().filter(|t| t.net_len > 0).map(|t| self.text_at(t.net_off, t.net_len).map(str::to_owned)).collect::<R<_>>()?
        };
        out.sort();
        out.dedup();
        Ok(out)
    }
    pub(super) fn sheet_net(&mut self, id: u64) -> R<Option<String>> {
        Ok(self.sheet_nets()?.of.get(&id).cloned())
    }
    /// The nets of the buses, bus entries and class labels, by way of the wires they lead to.
    fn find_buses(&self, tree: &Sexpr, sheet: &SheetConnectivity, ones: &HashMap<&str, String>, project: Option<&Project>, found: &mut SheetNets) {
        let buses = sheet_buses::Buses::read(tree);
        let id = |uuid: &str| uuid_words(uuid).and_then(|k| self.stable.get(&k)).copied();
        let texts = |n: &Sexpr| n.items().iter().skip(1).map(Sexpr::text).collect::<Vec<_>>();
        let aliases = tree.all("bus_alias").filter_map(|a| Some((a.arg(0), texts(a.get("members")?)))).collect();
        // A net goes by its label's name here, and by the project's name in the classes.
        let net = |name: String| {
            // A sheet's frame is on as many nets as it has pins.
            let one = |u: &String| id(u).is_some_and(|i| self.get(i).is_ok_and(|t| t.kind != KB_ITEM_SHEET));
            let drawn = sheet.net_uuids.get(&name).into_iter().flatten().filter(|u| one(u)).find_map(|u| ones.get(u.as_str()).cloned());
            let within = || project.and_then(|p| p.sheet.as_ref()).map(|s| format!("{}/{name}", s.trim_end_matches('/')));
            drawn.or_else(|| project.and_then(|p| p.meant(&name))).or_else(within).unwrap_or(name.clone())
        };
        for (uuids, name) in buses.named {
            let ids = uuids.iter().filter_map(|u| id(u)).collect();
            let own = members(&name, &aliases);
            found.inside.push(own.clone());
            let inside: Vec<String> = own.into_iter().map(net).collect();
            // Pins are the ones that are not known as items.
            let pins = uuids.iter().filter(|u| id(u).is_none()).filter_map(|u| uuid_words(u));
            found.sheet_pins.extend(pins.map(|p| (p, (inside.clone(), true))));
            let sheet = project.and_then(|p| p.sheet.as_deref()).unwrap_or("/").trim_end_matches('/');
            found.bus_names.push([format!("{sheet}/{name}"), name]);
            found.buses.push((ids, inside));
        }
        for (entry, wire) in buses.entries {
            found.entries.extend(id(&entry).zip(ones.get(wire.as_str()).cloned()));
        }
        for (pin, wire) in buses.pins {
            if let Some((pin, net)) = uuid_words(&pin).zip(ones.get(wire.as_str())) {
                found.sheet_pins.insert(pin, (vec![net.clone()], false));
            }
        }
        // A pin straight on a part's pin or another sheet's has no wire to ask.
        for pin in tree.all("sheet").flat_map(|s| s.all("pin")).filter_map(|p| p.get("uuid")).map(|u| u.arg(0)) {
            if let Some((pin, net)) = uuid_words(&pin).zip(ones.get(pin.as_str())) {
                found.sheet_pins.entry(pin).or_insert_with(|| (vec![net.clone()], false));
            }
        }
        for (line, class) in buses.flags {
            match (ones.get(line.as_str()), id(&line)) {
                (Some(net), _) => found.flags.push((net.clone(), class)),
                (None, Some(line)) => {
                    let nets = found.buses.iter().filter(|b| b.0.contains(&line)).flat_map(|b| b.1.clone()).collect::<Vec<_>>();
                    found.flags.extend(nets.into_iter().map(|net| (net, class.clone())));
                }
                _ => {}
            }
        }
    }
    /// The nets of this sheet, to be read once more only if something changed.
    pub(super) fn drawn_nets(&mut self) -> R<(&HashMap<u64, String>, &SheetNets)> {
        let nets = self.sheet_nets()?;
        Ok((&nets.of, nets))
    }
    pub(super) fn sheet_item_nets(&mut self) -> R<Vec<(String, String)>> {
        let nets = self.sheet_nets()?;
        let mut all: Vec<(u64, String)> = nets.of.iter().map(|(id, net)| (*id, net.clone())).chain(nets.entries.iter().cloned()).collect();
        for ((ids, _), names) in nets.buses.iter().zip(&nets.bus_names) {
            all.extend(ids.iter().flat_map(|id| names.iter().map(|n| (*id, n.clone()))));
        }
        all.into_iter().map(|(id, net)| Ok((self.uuid(id)?, net))).collect()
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
