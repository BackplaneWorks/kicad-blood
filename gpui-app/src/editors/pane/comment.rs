//! KiCad's "Comment to Backplane" key, the capability `comment-key-63`.
//!
//! An embedded KiCad posts key message 63 to its host's window. This pane is a view in the host's
//! own window, so the host hears an event instead, with what is selected:
//! `cx.subscribe(&pane, |host, pane, key: &CommentKey, cx| …)` on the pane it made, also when the
//! person is in another pane beside it. Without a subscriber the key does nothing. A text field
//! or a dialog keeps `;` for itself, so the host should not reserve it.
use super::*;
use serde::Serialize;

/// KiCad's `COMMENT_KEY_INDEX`, which is never one of the host's reserved chords.
pub const COMMENT_KEY_INDEX: u32 = 63;
/// KiCad's `EMBED_COMMENT::MAX_ITEMS`.
const MOST: usize = 500;

/// What a comment is about, as in KiCad's `CommentSelection{capture_only}` but for the picture.
/// Lengths are millimetres in the document, y down.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CommentKey {
    pub index: u32,
    pub document: PathBuf,
    /// The names of the sheets down to the one on screen, "/Power/"; empty on a board.
    pub sheet_path: String,
    pub references: Vec<String>,
    /// "U3.4"
    pub pins: Vec<String>,
    pub nets: Vec<String>,
    /// In the order they were chosen, at most 500.
    pub items: Vec<CommentItem>,
    pub truncated: bool,
    /// Left, top, right, bottom of what is chosen; of the view when nothing is.
    pub bounds: Option<Rect>,
    pub empty_selection: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CommentItem {
    /// "footprint", "pad", "track", "symbol", "wire", …
    pub kind: String,
    pub id: String,
    /// Of the part, also for its pads, pins and fields.
    pub reference: String,
    pub pin: String,
    pub net: String,
    /// The first copper layer of a pad, via or zone. Empty on a sheet and for a footprint, whose
    /// side is not told.
    pub layer: String,
    pub value: String,
    pub bounds: Option<Rect>,
}

impl EventEmitter<CommentKey> for KicadBloodPane {}

fn once(list: &mut Vec<String>, name: &str) {
    if !name.is_empty() && !list.iter().any(|n| n == name) {
        list.push(name.to_owned());
    }
}

fn first_layer(named: Option<String>) -> String {
    let named = named.unwrap_or_default();
    let all: Vec<&str> = named.split(", ").collect();
    let first = all.iter().find(|l| l.ends_with(".Cu")).or(all.first()).copied().unwrap_or_default();
    if matches!(first, "*.Cu" | "F&B.Cu") { "F.Cu".into() } else { first.to_owned() }
}

fn item(sheet: &mut Sheet, id: u64) -> Result<CommentItem, String> {
    let doc = &mut sheet.doc;
    let (kind, owner) = (doc.kind(id)?.0, doc.owner(id)?);
    let own = doc.properties(id)?;
    let of = |list: &[(String, String, bool)], name: &str| {
        list.iter().find(|p| p.0 == name).map(|p| p.1.clone()).unwrap_or_default()
    };
    let part = matches!(kind.as_str(), "footprint" | "symbol");
    let reference = if part { of(&own, "Reference") } else if owner != id { of(&doc.properties(owner)?, "Reference") } else { String::new() };
    let pin = if is_pad(id) || owner != id && kind == "pin" { format!("{reference}.{}", doc.pin_name(id)?) } else { String::new() };
    Ok(CommentItem {
        id: doc.uuid(id).unwrap_or_default(),
        net: if part { String::new() } else { doc.class_net(id).ok().flatten().unwrap_or_default() },
        layer: first_layer(["Layer", "From layer", "Layers"].map(|name| of(&own, name)).into_iter().find(|l| !l.is_empty())),
        value: if part { of(&own, "Value") } else { String::new() },
        bounds: sheet.scene.bounds_of(&[id]),
        kind, reference, pin,
    })
}

fn collect(sheet: &mut Sheet) -> CommentKey {
    let chosen = sheet.tools.ordered();
    let mut key = CommentKey {
        index: COMMENT_KEY_INDEX,
        document: sheet.doc.path().to_owned(),
        bounds: sheet.scene.bounds_of(&chosen),
        empty_selection: chosen.is_empty(),
        ..Default::default()
    };
    for id in chosen {
        // One that an agent just took away is nothing to comment on.
        let Ok(item) = item(sheet, id) else { continue };
        if matches!(item.kind.as_str(), "footprint" | "symbol") {
            once(&mut key.references, &item.reference);
        }
        once(&mut key.pins, &item.pin);
        once(&mut key.nets, &item.net);
        if key.items.len() < MOST { key.items.push(item) } else { key.truncated = true }
    }
    if key.empty_selection && let Some([w, h]) = sheet.view.size_px() {
        let ([x, y], scale) = sheet.view.camera();
        let (w, h) = (w / scale / 2., h / scale / 2.);
        key.bounds = Some([x - w, y - h, x + w, y + h]);
    }
    key
}

/// "/" for a root, "/Power/Buck/" below it.
fn sheet_path(nav: &HierarchyNavState) -> String {
    let (Some(tree), Some(node)) = (&nav.tree, nav.active_node()) else { return "/".into() };
    let mut above: Vec<_> = tree.nodes.iter()
        .filter(|n| n.depth > 0 && node.instance_path.strip_prefix(&n.instance_path).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
        .collect();
    above.sort_by_key(|n| n.depth);
    above.iter().fold("/".to_owned(), |path, n| format!("{path}{}/", n.name))
}

impl KicadBloodPane {
    /// The key itself, on the board or a sheet.
    pub(super) fn comment_key(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let mode = self.mode();
        let path = if mode == EditorMode::Schematic { sheet_path(&self.hierarchy) } else { String::new() };
        let key = CommentKey { sheet_path: path, ..collect(self.sheet()?) };
        // The host knows only the pane it made. That one may be drawing this one now.
        let main = self.group.main.clone();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, cx| cx.emit(key));
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn names_are_kept_once_and_in_order() {
        let mut list = vec![];
        for name in ["U3", "", "R1", "U3"] { once(&mut list, name); }
        assert_eq!(list, ["U3", "R1"]);
    }

    #[test]
    fn an_item_on_many_layers_goes_by_its_first_copper() {
        for (named, first) in [("F.Mask, B.Cu", "B.Cu"), ("*.Cu, *.Mask", "F.Cu"), ("Edge.Cuts", "Edge.Cuts"), ("", "")] {
            assert_eq!(first_layer(Some(named.into())), first);
        }
    }

    #[test]
    fn a_sheet_goes_by_the_names_above_it() {
        assert_eq!(sheet_path(&HierarchyNavState::default()), "/");
    }

    #[test]
    #[ignore = "KICAD_PROBE_BOARD with parts and connected pads, and KICAD_BLOOD_LIB"]
    fn a_comment_says_what_is_chosen() {
        let mut pcb = Sheet::new(Sheet::load(Path::new(&std::env::var("KICAD_PROBE_BOARD").unwrap()), None).unwrap());
        let none = collect(&mut pcb);
        assert!(none.empty_selection && none.items.is_empty() && none.references.is_empty());
        let pads: Vec<u64> = pcb.scene.pieces.iter().map(|p| p.1).filter(|id| is_pad(*id)).collect();
        let pad = pads.into_iter().find(|id| pcb.doc.class_net(*id).ok().flatten().is_some_and(|n| !n.is_empty())).unwrap();
        let part = pcb.doc.owner(pad).unwrap();
        pcb.tools.selection.extend([pad, part]);
        let key = collect(&mut pcb);
        assert_eq!((key.index, key.empty_selection, key.items.len()), (63, false, 2));
        assert_eq!(key.references.len(), 1);
        assert_eq!(key.pins, [format!("{}.{}", key.references[0], pcb.doc.pin_name(pad).unwrap())]);
        assert_eq!(key.nets, [pcb.doc.class_net(pad).unwrap().unwrap()]);
        assert!(key.bounds.is_some());
        let part = key.items.iter().find(|i| i.kind == "footprint").unwrap();
        assert!(part.net.is_empty() && part.id.len() == 36);
        assert!(key.items.iter().any(|i| i.kind == "pad" && i.layer.ends_with(".Cu")));
        assert!(key.items.iter().all(|i| i.reference == key.references[0]));
    }
}
