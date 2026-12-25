//! Ids for items that have none. Scripts write such files, and an item is edited by its id. KiCad
//! gives them ids when it reads the file and keeps them with the next save. Here an id comes from what
//! the item says, so a file read twice gets the same ones.
use std::collections::HashSet;
use std::ops::Range;

const BOARD: [&str; 12] = ["segment", "arc", "via", "image", "footprint", "module", "dimension", "table", "target", "point", "barcode", "group"];
const SHEET: [&str; 21] = [
    "wire", "bus", "junction", "no_connect", "bus_entry", "symbol", "sheet", "text", "text_box", "label", "global_label", "hierarchical_label",
    "netclass_flag", "directive_label", "polyline", "arc", "circle", "rectangle", "bezier", "image", "table",
];

/// A list: where it is, its first word, and how deep.
struct List<'a> {
    at: Range<usize>,
    head: &'a str,
    /// The number of the list it is in.
    of: usize,
    deep: usize,
}

/// The lists down to the third level, and inside those only the first words. `None` when a bracket is missing.
fn lists(text: &str) -> Option<Vec<List<'_>>> {
    let b = text.as_bytes();
    let (mut all, mut open): (Vec<List>, Vec<Option<usize>>) = (vec![], vec![]);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while *b.get(i)? != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'(' => {
                let deep = open.len();
                if deep < 4 {
                    let from = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_whitespace()).count();
                    let to = from + b[from..].iter().take_while(|c| !c.is_ascii_whitespace() && !matches!(c, b'(' | b')' | b'"')).count();
                    open.push(Some(all.len()));
                    let of = deep.checked_sub(1).and_then(|d| open[d]).unwrap_or(0);
                    all.push(List { at: i..i, head: &text[from..to], of, deep });
                } else {
                    open.push(None);
                }
            }
            b')' => {
                if let Some(n) = open.pop()? {
                    all[n].at.end = i + 1;
                }
                if open.is_empty() {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    (open.is_empty() && !all.is_empty()).then_some(all)
}

/// The value of an id list, `(uuid "...")` or `(tstamp ...)`.
fn value<'a>(text: &'a str, l: &List) -> &'a str {
    let inner = &text[l.at.start + 1..l.at.end - 1];
    inner.trim_start().trim_start_matches(l.head).trim().trim_matches('"')
}

/// The file with an id for each item without one, or `None` when nothing is missing.
pub(super) fn filled(text: &str) -> Option<String> {
    let all = lists(text)?;
    let board = match all[0].head {
        "kicad_pcb" => true,
        "kicad_sch" => false,
        _ => return None,
    };
    let version = all.iter().find(|l| l.deep == 1 && l.head == "version").and_then(|l| value(text, l).parse::<u64>().ok()).unwrap_or(0);
    let word = if board && version < 20231014 { "tstamp" } else { "uuid" };
    // Which lists have an id, and all the ids there are.
    let (mut known, mut used) = (vec![false; all.len()], HashSet::new());
    for l in all.iter().filter(|l| l.deep > 1) {
        let owner = &all[l.of];
        if matches!(l.head, "uuid" | "tstamp") || l.head == "id" && matches!(owner.head, "group" | "generated") {
            known[l.of] = true;
            used.insert(value(text, l).to_ascii_lowercase());
            // A rule area of a sheet goes by the id of its outline.
            if owner.head == "polyline" && all[owner.of].head == "rule_area" {
                known[owner.of] = true;
            }
        }
    }
    let wanted = |n: usize| {
        let l = &all[n];
        let within = &text[l.at.clone()];
        match (l.deep, board) {
            // Teardrops get theirs from where they are.
            (1, true) if l.head == "zone" => !within.contains("(teardrop"),
            (1, true) => l.head.starts_with("gr_") || BOARD.contains(&l.head),
            (1, false) => SHEET.contains(&l.head),
            (2, true) if matches!(all[l.of].head, "footprint" | "module") => {
                matches!(l.head, "pad" | "zone") || l.head.starts_with("fp_") || l.head == "property" && word == "uuid" && within.contains("(at ")
            }
            (2, false) => matches!((all[l.of].head, l.head), ("sheet", "pin") | ("rule_area", "polyline")),
            _ => false,
        }
    };
    let mut missing: Vec<usize> = (0..all.len()).filter(|n| !known[*n] && wanted(*n)).collect();
    if missing.is_empty() {
        return None;
    }
    missing.sort_by_key(|n| all[*n].at.end);
    let mut out = String::with_capacity(text.len() + missing.len() * 48);
    let mut done = 0;
    for n in missing {
        let List { at, .. } = &all[n];
        let id = (0u64..).map(|turn| made(&text[at.clone()], turn)).find(|id| used.insert(id.clone()))?;
        out.push_str(&text[done..at.end - 1]);
        out.push_str(&format!(" ({word} \"{id}\")"));
        done = at.end - 1;
    }
    out.push_str(&text[done..]);
    Some(out)
}

/// An id out of a text. Equal texts take turns.
fn made(text: &str, turn: u64) -> String {
    let half = |seed: u64| {
        let h = text.bytes().chain(turn.to_le_bytes()).fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3));
        // The last bytes would only reach the low bits.
        let h = (h ^ h >> 33).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^ h >> 33
    };
    let hi = half(0xcbf2_9ce4_8422_2325) & !0xf000 | 0x4000;
    let lo = half(0x9e37_79b9_7f4a_7c15) & !(3 << 62) | 1 << 63;
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", hi >> 32, hi >> 16 & 0xffff, hi & 0xffff, lo >> 48, lo & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(text: &str, what: &str) -> usize {
        text.matches(what).count()
    }

    #[test]
    fn items_without_an_id_get_one_and_the_rest_stays() {
        let text = r#"(kicad_pcb (version 20241229)
	(net 1 "A")
	(footprint "x:R" (layer "F.Cu") (at 1 2)
		(property "Reference" "R(1" (at 0 0) (layer "F.SilkS"))
		(property "Sheetfile" "a.kicad_sch")
		(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net 1 "A"))
		(pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu") (uuid "11111111-1111-4111-8111-111111111111")))
	(segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net 1))
	(segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net 1))
	(zone (net 1) (attr (teardrop (type padvia))))
	(group "" (id "22222222-2222-4222-8222-222222222222") (members))
)
"#;
        let new = filled(text).unwrap();
        // The part, its reference, a pad and both tracks.
        assert_eq!(count(&new, "(uuid"), 6, "{new}");
        assert!(filled(&new).is_none());
        assert_eq!(filled(text).as_ref(), Some(&new));
        let ids: HashSet<&str> = new.split("(uuid \"").skip(1).map(|s| &s[..36]).collect();
        assert_eq!(ids.len(), 6);
        let mut back = new.clone();
        for id in ids {
            back = back.replace(&format!(" (uuid \"{id}\")"), "");
        }
        assert_eq!(back, text.replace(" (uuid \"11111111-1111-4111-8111-111111111111\")", ""));
    }

    #[test]
    fn old_boards_and_sheets_use_their_own_words() {
        let old = filled("(kicad_pcb (version 20221018) (via (at 0 0)) (module \"m\" (property \"a\" \"b\" (at 0 0)) (fp_line (start 0 0))))").unwrap();
        assert_eq!((count(&old, "(tstamp"), count(&old, "(uuid")), (3, 0), "{old}");
        let sheet = r#"(kicad_sch (version 20250114) (lib_symbols (symbol "R")) (wire (pts (xy 0 0) (xy 1 0)))
 (rule_area (polyline (pts) (uuid "33333333-3333-4333-8333-333333333333"))) (sheet (at 0 0) (pin "A" input (at 0 0))))"#;
        let new = filled(sheet).unwrap();
        assert_eq!(count(&new, "(uuid"), 4, "{new}");
        let areas = r#"(kicad_sch (version 20250114) (text "x" (uuid "33333333-3333-4333-8333-333333333333")) (rule_area (polyline (pts)))
 (table (column_count 1) (cells (table_cell "a" (uuid "44444444-4444-4444-8444-444444444444")))))"#;
        let new = filled(areas).unwrap();
        assert_eq!(count(&new, "(uuid"), 4, "{new}");
        assert!(new.contains("(polyline (pts) (uuid") && filled(&new).is_none(), "{new}");
        assert!(filled("(kicad_pcb (via").is_none() && filled("").is_none() && filled("(kicad_sym (symbol \"R\"))").is_none());
    }

    /// `KICAD_TEST_BOARDS` names more files, boards or sheets. Those are only read.
    #[test]
    #[ignore = "requires the real Blood library"]
    fn a_file_out_of_a_script_is_edited_and_saved() {
        use super::super::*;
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/multiboard_sample/carrier");
        let dir = tempfile::tempdir().unwrap();
        for name in ["carrier.kicad_pcb", "carrier.kicad_sch", "carrier.kicad_pro"] {
            fs::copy(from.join(name), dir.path().join(name)).unwrap();
        }
        let path = dir.path().join("carrier.kicad_pcb");
        let text = fs::read_to_string(&path).unwrap();
        assert!(filled(&text).is_some());
        let mut doc = crate::engine::Document::open(&path).unwrap();
        assert!(!doc.dirty());
        let part = doc.find("J1").unwrap();
        doc.apply(&crate::engine::Edit::Move { ids: vec![part], delta: [1., 0.] }).unwrap();
        assert!(doc.dirty());
        doc.save().unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        assert!(saved != text && filled(&saved).is_none());
        let again = open_doc(&path).unwrap();
        assert!(again.items.iter().all(|t| t.kind == KB_ITEM_ZONE || (t.uuid_hi, t.uuid_lo) != (0, 0)));

        // A zone that alone has none is noticed too.
        let lone = dir.path().join("lone.kicad_pcb");
        let zone = r#"(zone (net "") (layer "F.Cu") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.2) (fill (thermal_gap 0.2) (thermal_bridge_width 0.3)) (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9))))"#;
        fs::write(&lone, format!("(kicad_pcb (version 20260206) (generator \"x\") (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal)) {zone})")).unwrap();
        assert!(open_doc(&lone).unwrap().items.iter().any(|t| t.kind == KB_ITEM_ZONE && (t.uuid_hi, t.uuid_lo) != (0, 0)));

        for path in std::env::var_os("KICAD_TEST_BOARDS").iter().flat_map(|v| std::env::split_paths(v).collect::<Vec<_>>()) {
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let start = std::time::Instant::now();
            let new = filled(&text);
            let took = start.elapsed();
            let Ok(doc) = open_doc(&path) else { println!("{}: does not open", path.display()); continue };
            let left = doc.items.iter().filter(|t| (t.uuid_hi, t.uuid_lo) == (0, 0) && !matches!(t.kind, KB_ITEM_ZONE | KB_ITEM_PIN | KB_ITEM_FIELD));
            let kinds: std::collections::BTreeSet<&str> = left.map(|t| kind_name(*t)).collect();
            println!("{}: {} ids added, {took:.1?}, still without: {kinds:?}", path.display(), new.map_or(0, |n| (n.len() - text.len()) / 46));
        }
    }
}
