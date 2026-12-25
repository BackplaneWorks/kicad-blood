//! Probe the other views without selecting, switching sheets or touching undo.
use super::*;

/// IDs are local to the sending view. Only logical addresses cross documents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbeEvent {
    pub document: PathBuf,
    /// Project path used for matching, possibly nominal for standalone designs.
    pub project: Option<PathBuf>,
    /// The full KiCad instance path, including the root UUID.
    pub sheet_path: Option<String>,
    pub selection: Vec<u64>,
    pub hover: Option<u64>,
    pub references: Vec<String>,
    /// Reference and pin number, including repeated pads of the same number.
    pub pins: Vec<(String, String)>,
    pub nets: Vec<String>,
}

impl EventEmitter<ProbeEvent> for KicadBloodPane {}

fn usable(reference: &str) -> bool {
    !reference.is_empty() && !reference.starts_with('#') && !reference.ends_with('?')
}

impl ProbeEvent {
    fn collect(&mut self, doc: &mut Document) {
        self.references.clear();
        self.pins.clear();
        self.nets.clear();
        let mut seen = HashSet::new();
        let ids = if self.hover.is_some() { self.hover.as_slice() } else { &self.selection };
        for &id in ids {
            let Ok(owner) = doc.owner(id) else { continue };
            if is_pad(id) || (owner != id && doc.kind(id).is_ok_and(|k| k.0 == "pin")) {
                let Ok(number) = doc.pin_name(id) else { continue };
                if !number.is_empty() && let Some(reference) = reference(doc, owner) {
                    self.pins.push((reference, number));
                }
                continue;
            }
            if !seen.insert(owner) { continue }
            if let Ok(Some(net)) = doc.class_net(owner) && !net.is_empty() {
                self.nets.push(net);
            } else if let Some(name) = reference(doc, owner) {
                self.references.push(name);
            }
        }
        self.references.sort_unstable();
        self.references.dedup();
        self.pins.sort_unstable();
        self.pins.dedup();
        self.nets.sort_unstable();
        self.nets.dedup();
    }

    fn board(&self, sheet: &mut Sheet) -> Vec<u64> {
        let mut ids = Vec::new();
        for name in &self.references {
            if let Ok(id) = sheet.doc.find(name) { ids.push(id); }
        }
        if self.pins.is_empty() { return ids }
        let mut wanted = HashMap::<u64, HashSet<&str>>::new();
        for (name, number) in &self.pins {
            if let Ok(owner) = sheet.doc.find(name) {
                wanted.entry(owner).or_default().insert(number);
            }
        }
        let mut seen = HashSet::new();
        for &(_, id) in sheet.scene.pieces.iter() {
            if is_pad(id)
                && let Ok(owner) = sheet.doc.owner(id)
                && let Some(numbers) = wanted.get(&owner)
                && seen.insert(id)
                && let Ok(n) = sheet.doc.pin_name(id)
                && numbers.contains(n.as_str())
            {
                ids.push(id);
            }
        }
        ids
    }

    fn schematic(&self, doc: &mut Document) -> Vec<u64> {
        let mut ids = HashSet::new();
        for name in &self.nets {
            if !name.is_empty() && let Ok(items) = doc.net_items(name) { ids.extend(items); }
        }
        // One reference can have several units in this instance. find() alone
        // rejects those as ambiguous. swappable() is cached per revision and copy.
        let mut units = HashSet::new();
        for name in &self.references {
            if let Ok(id) = doc.find(name) { ids.insert(id); }
            else { units.insert(name.to_ascii_uppercase()); }
        }
        if (!units.is_empty() || !self.pins.is_empty()) && let Ok(pins) = doc.swappable() {
            let wanted: HashSet<_> = self.pins.iter().map(|(r, n)| (r.to_ascii_uppercase(), n.as_str())).collect();
            for pin in pins.iter() {
                let name = pin.reference.to_ascii_uppercase();
                if units.contains(&name) { ids.insert(pin.symbol); }
                if wanted.contains(&(name, pin.number.as_str())) && let Some(id) = pin.id { ids.insert(id); }
            }
        }
        ids.into_iter().collect()
    }
}

fn reference(doc: &mut Document, owner: u64) -> Option<String> {
    if !matches!(doc.kind(owner).ok()?.0.as_str(), "symbol" | "footprint") { return None }
    doc.properties(owner).ok()?.into_iter().find(|p| p.0 == "Reference" && usable(&p.1)).map(|p| p.1)
}

/// The project browser may still hold the parent assembly or a previous project.
/// For a standalone child, pair its root schematic and board by stem.
fn scope(root: &Path, browser: Option<&project::Project>) -> PathBuf {
    let twin = root.with_extension("kicad_pro");
    if let Some(p) = browser
        && p.file.extension().is_some_and(|e| e == "kicad_pro")
        && p.file.parent() == root.parent()
        && !p.entries.iter().any(|e| e.depth == 2 && e.path == root)
        && (p.file == twin || !twin.is_file())
    {
        return p.file.clone();
    }
    twin
}

/// A late clear from one split must not erase another split's newer probe.
fn clear_from<'a>(owner: &mut Option<(Option<EntityId>, ProbeEvent)>, source: Option<EntityId>, scenes: impl Iterator<Item = &'a mut Scene>) -> bool {
    if owner.as_ref().map(|(id, _)| *id) != Some(source) { return false }
    *owner = None;
    let mut changed = false;
    for scene in scenes {
        changed |= scene.set_probe(&[], &[]);
    }
    changed
}

impl KicadBloodPane {
    fn probe_scope(&self, cx: &App) -> Option<PathBuf> {
        let mode = self.mode();
        let doc = self.sheets.get(&mode)?.doc.path();
        let root = self.hierarchy.tree.as_ref().filter(|tree| {
            mode == EditorMode::Schematic && tree.nodes.iter().any(|n| n.file == doc)
        }).map_or(doc, |tree| tree.root_file.as_path());
        Some(scope(root, self.project.read(cx).project()))
    }

    /// Apply an event from another view of this project. Receiving never emits.
    pub fn receive_probe(&mut self, event: &ProbeEvent, center: bool, cx: &mut Context<Self>) {
        self.probe_from_view(None, event, center, cx);
    }

    /// What a view of a whole system points at, on each of its boards: the event for the design shown here counts.
    pub(crate) fn receive_system_probe(&mut self, source: EntityId, events: &[ProbeEvent], center: bool, cx: &mut Context<Self>) {
        let scope = self.probe_scope(cx);
        let mine = scope.as_ref().and_then(|s| events.iter().find(|e| e.project.as_ref().is_some_and(|p| super::super::multiboard_view::same_place(p, s))));
        let event = ProbeEvent { project: scope.clone(), ..mine.cloned().unwrap_or_default() };
        self.probe_from_view(Some(source), &event, center, cx);
    }

    /// A guest points at something in the designs beside it, or at nothing any more.
    pub(crate) fn guest_probe(&mut self, source: EntityId, events: Vec<ProbeEvent>, cx: &mut Context<Self>) {
        let group = self.group.clone();
        cx.defer(move |cx| {
            for pane in group.editors() {
                pane.update(cx, |p, cx| p.receive_system_probe(source, &events, true, cx));
            }
            for guest in group.guests().iter().filter(|g| g.id() != source) {
                guest.probe(source, &events, cx);
            }
        });
    }

    /// The design that has just come up here can be another board of what a guest points at. What an editor
    /// beside it points at here comes first.
    pub(super) fn ask_guests(&mut self, cx: &mut Context<Self>) {
        for guest in self.group.guests() {
            let events = guest.pointed_at(cx);
            if self.probe_from.is_none() && !events.is_empty() {
                self.receive_system_probe(guest.id(), &events, false, cx);
            }
        }
    }

    fn remove_probe(&mut self, source: Option<EntityId>, cx: &mut Context<Self>) {
        let scenes = self.sheets.values_mut().chain(self.parked_schematics.values_mut()).map(|s| &mut s.scene);
        if clear_from(&mut self.probe_from, source, scenes) { cx.notify(); }
    }

    fn probe_from_view(&mut self, source: Option<EntityId>, event: &ProbeEvent, center: bool, cx: &mut Context<Self>) {
        if event.references.is_empty() && event.pins.is_empty() && event.nets.is_empty() {
            return self.remove_probe(source, cx);
        }
        let mode = self.mode();
        let outside = event.project.as_ref().zip(self.probe_scope(cx))
            .is_some_and(|(source, here)| !is_file(source, &here));
        if outside || !matches!(mode, EditorMode::Pcb | EditorMode::Schematic) {
            return self.remove_probe(source, cx);
        }
        // Only the visible document owns the overlay. Parked scenes may return later.
        for (_, sheet) in self.sheets.iter_mut().filter(|(m, _)| **m != mode) {
            sheet.scene.set_probe(&[], &[]);
        }
        for sheet in self.parked_schematics.values_mut() { sheet.scene.set_probe(&[], &[]); }
        let Some(sheet) = self.sheets.get_mut(&mode) else { return };
        self.probe_from = Some((source, event.clone()));
        let ids = match mode {
            EditorMode::Schematic => event.schematic(&mut sheet.doc),
            EditorMode::Pcb => event.board(sheet),
            _ => return,
        };
        let nets = if mode == EditorMode::Pcb { event.nets.as_slice() } else { &[] };
        let mut changed = sheet.scene.set_probe(&ids, nets);
        if center && event.hover.is_none() && let Some([x, y, r, b]) = sheet.scene.probe_bounds() {
            let scale = sheet.view.camera().1;
            changed |= sheet.view.set_camera([(x + r) / 2., (y + b) / 2.], scale);
        }
        if changed { cx.notify(); }
    }

    pub(crate) fn live_probe(&mut self, hover: Option<u64>, center: bool, cx: &mut Context<Self>) {
        let mode = self.mode();
        if !matches!(mode, EditorMode::Schematic | EditorMode::Pcb) { return }
        let project = self.probe_scope(cx);
        let Some(sheet) = self.sheets.get_mut(&mode) else { return };
        let mut event = ProbeEvent {
            document: sheet.doc.path().to_owned(),
            project,
            sheet_path: if mode == EditorMode::Schematic { sheet.doc.shown_copy().or_else(|| self.hierarchy.active_instance()).map(|(_, path)| path) } else { None },
            selection: sheet.tools.ordered(),
            hover,
            ..Default::default()
        };
        event.collect(&mut sheet.doc);
        self.probe_clear = Some(ProbeEvent {
            document: event.document.clone(),
            project: event.project.clone(),
            sheet_path: event.sheet_path.clone(),
            ..Default::default()
        });
        self.send_probe(event, center, cx);
    }

    /// The tab may already have lost its document. Keep its last address for the embedder.
    pub(super) fn clear_live_probe(&mut self, cx: &mut Context<Self>) {
        // The peer's selection can outlive this tab. Clear its local IDs immediately.
        let incoming = self.probe_from.take();
        for sheet in self.sheets.values_mut().chain(self.parked_schematics.values_mut()) {
            sheet.scene.set_probe(&[], &[]);
        }
        self.probe_from = incoming.filter(|(source, event)| source.is_some() && event.hover.is_none());
        if let Some(clear) = self.probe_clear.take() {
            self.send_probe(clear, false, cx);
        }
    }

    /// Resolve the same logical selection against the newly displayed copy or edit.
    /// A replay must never move the viewport or send a selection back.
    pub(super) fn refresh_received_probe(&mut self, cx: &mut Context<Self>) {
        if let Some((source, event)) = self.probe_from.clone() {
            self.probe_from_view(source, &event, false, cx);
        }
    }

    fn send_probe(&self, event: ProbeEvent, center: bool, cx: &mut Context<Self>) {
        cx.emit(event.clone());
        let source = self.id();
        let (peers, guests) = (self.other_panes(), self.group.guests());
        if peers.is_empty() && guests.is_empty() { return }
        // A parent can still be rendering its child. Update after that borrow ends.
        cx.defer(move |cx| {
            for peer in peers {
                peer.update(cx, |pane, cx| pane.probe_from_view(Some(source), &event, center, cx));
            }
            for guest in guests {
                guest.probe(source, std::slice::from_ref(&event), cx);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn child_designs_do_not_share_the_outer_browser_scope() {
        let mut browser = project::Project { file: "system.kicad_mbsch".into(), ..Default::default() };
        let a = Path::new("a/main.kicad_pcb");
        let b = Path::new("b/main.kicad_sch");
        for outer in ["system.kicad_mbsch", "system.kicad_pro", "a/main.kicad_pro"] {
            browser.file = outer.into();
            assert_ne!(scope(a, Some(&browser)), scope(b, Some(&browser)));
            assert_eq!(scope(a, Some(&browser)), scope(Path::new("a/main.kicad_sch"), None));
        }
    }

    #[test]
    fn only_the_sending_view_clears_visible_and_parked_probes() {
        let mut scenes = [Scene::new(vec![]), Scene::new(vec![])];
        for scene in &mut scenes {
            scene.selected.insert(4);
            scene.highlighted.insert(5);
            scene.lit_nets.insert(6);
            scene.set_probe(&[7], &[]);
        }
        let event = ProbeEvent { references: vec!["R1".into()], ..Default::default() };
        let mut owner = Some((Some(EntityId::from(2u64)), event.clone()));
        assert!(!clear_from(&mut owner, Some(EntityId::from(1u64)), scenes.iter_mut()));
        assert!(!clear_from(&mut owner, None, scenes.iter_mut()));
        assert_eq!(owner.as_ref().unwrap().1, event);
        assert!(scenes.iter_mut().all(|s| !s.set_probe(&[7], &[])));
        assert!(clear_from(&mut owner, Some(EntityId::from(2u64)), scenes.iter_mut()));
        assert_eq!(owner, None);
        for scene in &mut scenes {
            assert!(!scene.set_probe(&[], &[]));
            assert!(scene.selected.contains(&4) && scene.highlighted.contains(&5) && scene.lit_nets.contains(&6));
        }
    }

    #[test]
    fn annotations_only() {
        for item in ["", "#PWR02", "R?"] { assert!(!usable(item)); }
        assert!(usable("U12"));
    }

    #[test]
    #[ignore = "KICAD_PROBE_BOARD and KICAD_PROBE_SHEET with a common part and connected net"]
    fn pin_pad_and_net_both_ways() {
        let load = |key| Sheet::new(Sheet::load(Path::new(&std::env::var(key).unwrap()), None).unwrap());
        let mut pcb = load("KICAD_PROBE_BOARD");
        let mut sch = load("KICAD_PROBE_SHEET");
        let pins = sch.doc.swappable().unwrap();
        let mut checked = 0;
        for pin in pins.iter().filter(|p| p.id.is_some() && usable(&p.reference)) {
            let id = pin.id.unwrap();
            let mut from_sheet = ProbeEvent { selection: vec![pin.symbol], hover: Some(id), ..Default::default() };
            from_sheet.collect(&mut sch.doc);
            assert_eq!(from_sheet.pins, [(pin.reference.clone(), pin.number.clone())]);
            assert!(from_sheet.references.is_empty());
            let pads = from_sheet.board(&mut pcb);
            let Some(&pad) = pads.first() else { continue };
            let mut back = ProbeEvent { selection: vec![pad], ..Default::default() };
            back.collect(&mut pcb.doc);
            assert!(back.schematic(&mut sch.doc).contains(&id));
            from_sheet.hover = None;

            from_sheet.collect(&mut sch.doc);
            assert_eq!(from_sheet.board(&mut pcb), [pcb.doc.owner(pad).unwrap()]);
            let Some(net) = pcb.doc.class_net(pad).unwrap() else { continue };
            let mut trace = ProbeEvent { nets: vec![net.clone()], ..Default::default() };
            let ids = trace.schematic(&mut sch.doc);
            let Some(&wire) = ids.iter().find(|id| sch.doc.kind(**id).unwrap().0 == "wire") else { continue };

            trace.selection.push(wire);
            trace.collect(&mut sch.doc);
            assert_eq!(trace.nets, [net]);
            pcb.scene.set_probe(&[], &trace.nets);
            assert!(pcb.scene.probe_bounds().is_some());
            assert!(pcb.scene.set_probe(&[], &[]));
            assert!(pcb.scene.probe_bounds().is_none());
            assert!(pcb.tools.selection.is_empty() && sch.tools.selection.is_empty());
            checked += 1;
            if checked == 5 { break }
        }
        assert!(checked > 0);
    }

    #[test]
    #[ignore = "KICAD_PROBE_ROOT with a repeated sheet using distinct references"]
    fn reused_file_follows_instance() {
        let root = PathBuf::from(std::env::var_os("KICAD_PROBE_ROOT").unwrap());
        let project = root.file_stem().unwrap().to_str().unwrap();
        let mut nav = HierarchyNavState::default();
        nav.load_root(&root).unwrap();
        let tree = nav.tree.unwrap();
        let copies = tree.nodes.iter().map(|n| tree.find_by_file(&n.file)).find(|v| v.len() > 1).unwrap();
        let mut doc = Document::open(&copies[0].file).unwrap();
        let refs = tree.refs_for_instance(&copies[0].instance_path);
        let others = tree.refs_for_instance(&copies[1].instance_path);
        let (uuid, name) = refs.iter().find(|(id, r)| usable(r) && others.get(*id).is_some_and(|b| usable(b) && b != *r)).unwrap();
        let mut event = ProbeEvent::default();
        for i in [0, 1, 0] {
            doc.show_copy(project, &tree.kicad_instance_path(copies[i])).unwrap();
            let id = doc.find(uuid).unwrap();
            if i == 1 { assert!(!event.schematic(&mut doc).contains(&id)); }
            event.selection = vec![id];
            event.collect(&mut doc);
            assert_eq!(event.references, [if i == 0 { name.clone() } else { others[uuid].clone() }]);
            assert!(event.schematic(&mut doc).contains(&id));
        }
    }
}
