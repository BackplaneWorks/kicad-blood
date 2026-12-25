//! Cut, copy and paste between sheets, boards, windows and KiCad.
use super::*;
use std::borrow::Cow;

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

/// The project's choices in Annotate.
pub(super) struct Rules {
    start: u64,
    /// So many numbers for each page.
    by: Option<u64>,
    pub(super) shared: bool,
}
impl Rules {
    /// On the sheet in this place of the page order, numbers by the page come after this.
    pub(super) fn after(&self, place: usize) -> Option<u64> {
        self.by.map(|n| (place as u64 + 1) * n)
    }
}

impl KicadBloodPane {
    /// The selection, or what is under the cursor, onto the clipboard.
    pub(super) fn copy(&mut self, cut: bool, cx: &mut Context<Self>) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let spared = cut && !filter.is_enabled(ui::FilterCategory::LockedItems);
        let _turn = sheet.doc.turn()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.asked(&mut pick);
        if ids.is_empty() {
            return Err(format!("Select what to {}", if cut { "cut" } else { "copy" }));
        }
        // As in KiCad one locked item keeps all from being cut, before anything is copied, also when it is only
        // under the cursor.
        if spared {
            for id in &ids {
                if sheet.doc.kind(*id)?.1 {
                    return Err("Nothing was cut, as some of it is locked. L unlocks it".into());
                }
            }
        }
        // Held by the cursor when that is among the items, else by their middle.
        let area = sheet.bounds_of(&ids).unwrap_or_default();
        let inside = |p: &XY| p[0] >= area[0] && p[0] <= area[2] && p[1] >= area[1] && p[1] <= area[3];
        let middle = [(area[0] + area[2]) / 2., (area[1] + area[3]) / 2.];
        let from = sheet.view.snap(sheet.view.cursor.filter(inside).unwrap_or(middle));
        let text = sheet.doc.copy_out(&ids, from)?;
        // As in KiCad a pad is copied and stays in its footprint.
        let (pads, others): (Vec<u64>, Vec<u64>) = ids.iter().partition(|id| is_pad(**id));
        let ids = match cut {
            true if pads.is_empty() => sheet.doc.cut_ids(&text, &ids)?,
            true if others.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                sheet.tools.selection.clear();
                self.message = Some(format!("Copied {}. A pad cannot be cut out of its footprint", count(pads.len())));
                return Ok(());
            }
            true => {
                let theirs = sheet.doc.copy_out(&others, from)?;
                sheet.doc.cut_ids(&theirs, &others)?
            }
            false => ids,
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        if cut {
            sheet.tools.selection.clear();
            self.apply(&[Edit::Delete { ids: ids.clone() }])?;
        }
        self.message = Some(format!("{} {}", if cut { "Cut" } else { "Copied" }, count(ids.len())));
        Ok(())
    }
    /// The words of what is chosen, for other programs.
    pub(super) fn copy_text(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (sheet, filter) = self.picked()?;
        let _turn = sheet.doc.turn()?;
        let (tools, mut pick) = sheet.picking(filter);
        let ids = tools.asked(&mut pick);
        if ids.is_empty() {
            return Err("Select what to copy".into());
        }
        cx.write_to_clipboard(ClipboardItem::new_string(sheet.doc.said(&ids)?));
        self.message = Some("Copied as text".into());
        Ok(())
    }
    /// What is on the clipboard follows the cursor until a click.
    pub(super) fn paste(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).ok_or("The clipboard is empty")?;
        self.hold_clip(text)
    }
    /// A new table made from the board, of the kind `kind`, hangs on the pointer until it is put down.
    pub(super) fn hold_table(&mut self, kind: &str, name: &str) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("Open a board first".into());
        }
        let sheet = self.sheet()?;
        let (text, layer) = sheet.doc.new_drawing(kind, &sheet.tools.layer)?;
        self.hold_clip(text)?;
        self.message = Some(format!("Click where the {name} goes on {layer}"));
        Ok(())
    }
    /// A map belongs to the whole board, so there is no place to click.
    pub(super) fn add_drill_map(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("Open a board first".into());
        }
        let sheet = self.sheet()?;
        let (text, layer) = sheet.doc.new_drawing("drill_map", &sheet.tools.layer)?;
        self.apply(&[Edit::Paste { text, from: [0.; 2], to: [0.; 2], numbers: None }])?;
        self.message = Some(format!("The drill map is on {layer}. Move it aside or change it under Properties"));
        Ok(())
    }
    /// Asks for a picture's file. Without a file chooser its name is typed in.
    pub(super) fn ask_picture(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let path = self.sheet()?.doc.path().to_owned();
        let options = PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Place".into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let chosen = match answer.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => return,
                _ => None,
            };
            let _ = this.update(cx, |this, cx| {
                // Another document may have come up meanwhile.
                if this.sheet().is_ok_and(|s| s.doc.path() == path) {
                    match chosen {
                        Some(file) => {
                            if let Err(e) = this.hold_picture(&file) {
                                this.message = Some(e);
                            }
                        }
                        None => this.ask(Ask::Picture, ""),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        Ok(())
    }
    /// The picture follows the cursor until a click.
    pub(super) fn hold_picture(&mut self, file: &std::path::Path) -> Result<(), String> {
        const MOST: u64 = 32 << 20;
        let size = std::fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?.len();
        if size > MOST {
            return Err("Pictures can be up to 32 MB, as all of it goes into the design's file".into());
        }
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let board = self.mode() == EditorMode::Pcb;
        let sheet = self.sheet()?;
        let layers = if board { Some(sheet.doc.section("layers")?) } else { None };
        let text = crate::engine::picture_clip(&bytes, layers.as_ref().map(|l| (l, sheet.tools.layer.as_str())))?;
        self.hold_clip(text)
    }
    pub(super) fn hold_clip(&mut self, text: String) -> Result<(), String> {
        let board = self.mode() == EditorMode::Pcb;
        let sheet = self.sheet()?;
        let clip = crate::engine::glimpse(&text, board)?;
        let area = clip.shapes.iter().map(|i| i.bounds()).reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]);
        // A board's clipboard has its origin where it is held; a sheet's has the items where they were.
        let from = match area {
            Some([x, y, r, b]) if !board => sheet.view.snap([(x + r) / 2., (y + b) / 2.]),
            _ => [0.; 2],
        };
        let mut shapes = clip.shapes;
        sheet.pasting = None;
        if !board {
            // Numbered as they will be, as in KiCad. Whatever stands in the way is told when it is put down.
            let edit = Edit::Paste { text: text.clone(), from, to: from, numbers: None };
            if let Ok([edit]) = self.numbered(&[edit]).as_deref() {
                let sheet = self.sheet()?;
                shapes = sheet.doc.ghost(std::slice::from_ref(edit)).unwrap_or(shapes);
                sheet.pasting = Some(edit.clone());
            }
        }
        self.sheet()?.tools.hold(text, shapes, from);
        self.message = None;
        Ok(())
    }
    /// Pasted and new symbols on a sheet with the references that the whole project has.
    pub(super) fn numbered<'a>(&mut self, edits: &'a [Edit]) -> Result<Cow<'a, [Edit]>, String> {
        let open = |e: &Edit| matches!(e, Edit::Paste { numbers: None, .. } | Edit::Duplicate { numbers: None, .. } | Edit::PlaceSymbol { numbers: None, .. } | Edit::Sheet { .. });
        if self.mode() != EditorMode::Schematic || !edits.iter().any(open) {
            return Ok(edits.into());
        }
        let sheets = self.sheets_now()?;
        let all: Vec<String> = sheets.iter().flat_map(|(_, sheet)| crate::engine::references(sheet)).collect();
        let parts: Vec<(String, String, String, u32)> = sheets.iter().flat_map(|(_, sheet)| crate::engine::part_units(sheet)).collect();
        let mut edits = edits.to_vec();
        for e in &mut edits {
            match e {
                Edit::Paste { numbers: numbers @ None, .. }
                | Edit::Duplicate { numbers: numbers @ None, .. }
                | Edit::PlaceSymbol { numbers: numbers @ None, .. } => *numbers = self.numbers_with_parts(all.clone(), parts.clone()),
                Edit::Sheet { pages, .. } if pages.is_empty() => *pages = self.pages(),
                _ => {}
            }
        }
        Ok(edits.into())
    }
    /// How the project numbers new symbols on this sheet, as Annotate was last set for it.
    pub(super) fn numbers_with_parts(&mut self, taken: Vec<String>, parts: Vec<(String, String, String, u32)>) -> Option<crate::editors::tools::Numbers> {
        let file = self.sheet().ok()?.doc.path().to_owned();
        let rules = self.numbering_rules();
        let tree = self.hierarchy.tree.as_ref()?;
        let copies = tree.in_page_order().into_iter().enumerate().filter(|(_, n)| is_file(&n.file, &file));
        let copies = copies.map(|(i, n)| (tree.kicad_instance_path(n), rules.after(i).unwrap_or(rules.start))).collect();
        Some(crate::editors::tools::Numbers { taken, parts, copies, by_page: rules.by.is_some(), shared: rules.shared })
    }
    pub(super) fn numbering_rules(&self) -> Rules {
        let file = self.hierarchy.tree.as_ref().map(|t| t.root_file.with_extension("kicad_pro"));
        let project: serde_json::Value = file.and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let how = &project["schematic"];
        Rules {
            start: how["annotate_start_num"].as_u64().unwrap_or(0),
            by: match how["annotation"]["method"].as_u64() {
                Some(1) => Some(100),
                Some(2) => Some(1000),
                _ => None,
            },
            shared: how["annotation"]["reused_sheet_suffixes"].as_bool() == Some(true),
        }
    }
}
