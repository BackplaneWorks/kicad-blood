//! Cut, copy and paste between sheets, boards, windows and KiCad.
use super::*;
use std::borrow::Cow;

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

impl KicadBloodPane {
    /// The selection, or what is under the cursor, onto the clipboard.
    pub(super) fn copy(&mut self, cut: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let _turn = sheet.doc.turn()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.chosen(&mut pick);
        if ids.is_empty() {
            return Err(format!("Select what to {}", if cut { "cut" } else { "copy" }));
        }
        // Held by the cursor when that is among the items, else by their middle.
        let area = sheet.bounds_of(&ids).unwrap_or_default();
        let inside = |p: &XY| p[0] >= area[0] && p[0] <= area[2] && p[1] >= area[1] && p[1] <= area[3];
        let middle = [(area[0] + area[2]) / 2., (area[1] + area[3]) / 2.];
        let from = sheet.view.snap(sheet.view.cursor.filter(inside).unwrap_or(middle));
        let text = sheet.doc.copy_out(&ids, from)?;
        let ids = if cut { sheet.doc.cut_ids(&text, &ids)? } else { ids };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            sheet.tools.selection.clear();
            self.apply(&[Edit::Delete { ids: ids.clone() }])?;
        }
        self.message = Some(format!("{} {}", if cut { "Cut" } else { "Copied" }, count(ids.len())));
        Ok(())
    }
    /// What is on the clipboard follows the cursor until a click.
    pub(super) fn paste(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).ok_or("The clipboard is empty")?;
        let board = self.mode() == EditorMode::Pcb;
        let sheet = self.sheet()?;
        let clip = crate::engine::glimpse(&text, board)?;
        let area = clip.shapes.iter().map(|i| i.bounds()).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        // A board's clipboard has its origin where it is held; a sheet's has the items where they were.
        let from = match area {
            Some([x, y, r, b]) if !board => sheet.view.snap([(x + r) / 2., (y + b) / 2.]),
            _ => [0.; 2],
        };
        sheet.tools.hold(text, clip.shapes, from);
        self.message = match clip.left_out {
            0 => None,
            1 => Some("A sheet is left out: sheets cannot be pasted yet".into()),
            n => Some(format!("{n} sheets are left out: sheets cannot be pasted yet")),
        };
        Ok(())
    }
    /// Pasted and new symbols on a sheet with the references that the whole project has.
    pub(super) fn numbered<'a>(&mut self, edits: &'a [Edit]) -> Result<Cow<'a, [Edit]>, String> {
        let open = |e: &Edit| matches!(e, Edit::Paste { numbers: None, .. } | Edit::Duplicate { numbers: None, .. } | Edit::PlaceSymbol { numbers: None, .. } | Edit::Sheet { .. });
        if self.mode() != EditorMode::Schematic || !edits.iter().any(open) {
            return Ok(edits.into());
        }
        let all: Vec<String> = self.sheets_now()?.iter().flat_map(|(_, sheet)| crate::engine::references(sheet)).collect();
        let mut edits = edits.to_vec();
        for e in &mut edits {
            match e {
                Edit::Paste { numbers: numbers @ None, .. }
                | Edit::Duplicate { numbers: numbers @ None, .. }
                | Edit::PlaceSymbol { numbers: numbers @ None, .. } => *numbers = self.numbers(all.clone()),
                Edit::Sheet { pages, .. } if pages.is_empty() => *pages = self.pages(),
                _ => {}
            }
        }
        Ok(edits.into())
    }
    /// How the project numbers new symbols on this sheet, as Annotate was last set for it.
    fn numbers(&mut self, taken: Vec<String>) -> Option<crate::editors::tools::Numbers> {
        let file = self.sheet().ok()?.doc.path().to_owned();
        let tree = self.hierarchy.tree.as_ref()?;
        let project = std::fs::read(tree.root_file.with_extension("kicad_pro")).ok();
        let project: serde_json::Value = project.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let how = &project["schematic"];
        let start = how["annotate_start_num"].as_u64().unwrap_or(0);
        let copies = tree.in_page_order().into_iter().enumerate().filter(|(_, n)| is_file(&n.file, &file));
        let after = |i: usize| match how["annotation"]["method"].as_u64() {
            Some(1) => (i as u64 + 1) * 100,
            Some(2) => (i as u64 + 1) * 1000,
            _ => start,
        };
        let copies = copies.map(|(i, n)| (tree.kicad_instance_path(n), after(i))).collect();
        Some(crate::editors::tools::Numbers { taken, copies, by_page: matches!(how["annotation"]["method"].as_u64(), Some(1 | 2)), shared: how["annotation"]["reused_sheet_suffixes"].as_bool() == Some(true) })
    }
}
