//! Native GPUI Drawing Sheet Editor (`.kicad_wks`, KiCad `pl_editor` parity).
//!
//! Parses and edits KiCad drawing sheet templates (`kicad_wks` / `page_layout`), renders live
//! previews on the GPU 2D canvas via [`crate::canvas::worksheet`], and supports add/edit/duplicate/
//! delete of `line`, `rect`, `tbtext`, `polygon`, and `bitmap` items, undo/redo, paper-size preview switching, and
//! checked saves via [`crate::engine::replace_unchanged`].

use super::board_setup::{Clip, TextBox};
use std::cell::RefCell;
use std::rc::Rc;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
    Point as GpuiPoint, Render, ScrollDelta, ScrollWheelEvent, SharedString, UTF16Selection,
    Window, div, px, size,
};

use crate::canvas::worksheet::{Layout, Template, anchored, margins};
use crate::canvas::{self, Scene, Viewport};
use crate::editors::page_settings::PageSettings;
use crate::editors::sexpr::{self, Sexpr, atom, list, num, quote};
use crate::theme::Theme;
use crate::ui::{Icon, icon, tooltip};
use base64::Engine;

pub const WKS_CORNERS: [&str; 4] = ["rbcorner", "lbcorner", "rtcorner", "ltcorner"];

/// Event emitted by [`WksEditorView`] when the file is saved.
#[derive(Clone, Debug)]
pub enum WksEditorEvent {
    Saved(PathBuf),
}

/// Summary of one editable drawing-sheet item inside the root `(kicad_wks ...)` list.
#[derive(Clone, Debug, PartialEq)]
pub struct WksItemSummary {
    /// Index into the root `Sexpr::List` children.
    pub root_idx: usize,
    pub kind: String,
    pub name: String,
    pub text: Option<String>,
    pub pos_x: Option<f64>,
    pub pos_y: Option<f64>,
    pub pos_corner: Option<String>,
    pub end_x: Option<f64>,
    pub end_y: Option<f64>,
    pub end_corner: Option<String>,
    pub linewidth: Option<f64>,
}

/// Lossless `.kicad_wks` document with undo/redo and checked disk saves.
#[derive(Clone, Debug)]
pub struct WksDocument {
    pub path: PathBuf,
    pub root: Sexpr,
    disk_bytes: Option<Vec<u8>>,
    saved_root: Sexpr,
    undo: Vec<Sexpr>,
    redo: Vec<Sexpr>,
}

impl WksDocument {
    /// Opens an existing `.kicad_wks` file from disk.
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let bytes =
            std::fs::read(&path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|e| format!("{} is not valid UTF-8: {e}", path.display()))?;
        let root = sexpr::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if !matches!(root.key(), "kicad_wks" | "page_layout") {
            return Err(format!(
                "{} is not a KiCad drawing sheet (expected kicad_wks/page_layout, got {})",
                path.display(),
                root.key()
            ));
        }
        Ok(Self {
            path,
            saved_root: root.clone(),
            root,
            disk_bytes: Some(bytes),
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    /// Creates a new minimal `.kicad_wks` template in memory (not written until [`Self::save`]).
    pub fn new_blank(path: PathBuf) -> Self {
        let src = r#"(kicad_wks
	(version 20220228)
	(generator "pl_editor")
	(setup
		(textsize 1.5 1.5)
		(linewidth 0.15)
		(textlinewidth 0.15)
		(left_margin 10)
		(right_margin 10)
		(top_margin 10)
		(bottom_margin 10)
	)
	(rect
		(name "Border")
		(start 0 0 ltcorner)
		(end 0 0 rbcorner)
		(linewidth 0.15)
	)
	(rect
		(name "TitleBlock")
		(start 110 34 rbcorner)
		(end 0 0 rbcorner)
		(linewidth 0.15)
	)
	(tbtext "Title: ${TITLE}"
		(name "Title")
		(pos 108 18 rbcorner)
	)
	(tbtext "Rev: ${REVISION}  Date: ${ISSUE_DATE}"
		(name "RevDate")
		(pos 108 8 rbcorner)
	)
)"#;
        let root = sexpr::parse(src).expect("built-in blank kicad_wks must parse");
        Self {
            path,
            saved_root: root.clone(),
            root,
            disk_bytes: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub fn is_unsaved(&self) -> bool {
        self.disk_bytes.is_none() || self.root != self.saved_root
    }

    pub fn to_file_string(&self) -> String {
        self.root.to_file()
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.root.clone());
        self.redo.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.root.clone());
        self.root = prev;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.root.clone());
        self.root = next;
        true
    }

    /// Checked save: refuses to overwrite if the file changed on disk since last open/save.
    pub fn save(&mut self) -> Result<(), String> {
        let out = self.to_file_string();
        if let Some(expected) = &self.disk_bytes {
            crate::engine::replace_unchanged(&self.path, expected, out.as_bytes())
                .map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Cannot create {}: {e}", parent.display()))?;
            }
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&self.path)
                .map_err(|e| format!("Cannot create {}: {e}", self.path.display()))?;
            file.write_all(out.as_bytes())
                .map_err(|e| format!("Cannot write {}: {e}", self.path.display()))?;
        }
        self.disk_bytes = Some(out.into_bytes());
        self.saved_root = self.root.clone();
        Ok(())
    }

    /// Lists all drawable items (`rect`, `line`, `tbtext`, `polygon`, `bitmap`) in root order.
    pub fn items(&self) -> Vec<WksItemSummary> {
        self.root
            .items()
            .iter()
            .enumerate()
            .filter_map(|(idx, node)| {
                let kind = node.key();
                if !matches!(kind, "rect" | "line" | "tbtext" | "polygon" | "bitmap") {
                    return None;
                }
                let name = node.get("name").map(|n| n.arg(0)).unwrap_or_default();
                let text = if kind == "tbtext" {
                    Some(node.arg(0))
                } else {
                    None
                };
                let (pos_x, pos_y, pos_corner) =
                    parse_xy_corner(node.get("pos").or_else(|| node.get("start")));
                let (end_x, end_y, end_corner) = parse_xy_corner(node.get("end"));
                let linewidth = node.get("linewidth").and_then(|n| n.num(0));
                Some(WksItemSummary {
                    root_idx: idx,
                    kind: kind.to_owned(),
                    name,
                    text,
                    pos_x,
                    pos_y,
                    pos_corner,
                    end_x,
                    end_y,
                    end_corner,
                    linewidth,
                })
            })
            .collect()
    }

    /// Appends a new `line`, `rect`, `polygon`, or `tbtext` item and returns its `root_idx`.
    pub fn add_item(&mut self, kind: &str) -> Result<usize, String> {
        let count = self.items().len() + 1;
        let node = match kind {
            "line" => list(
                "line",
                vec![
                    list("name", vec![quote(&format!("Line{count}"))]),
                    list("start", vec![num(110.0), num(12.0), atom("rbcorner")]),
                    list("end", vec![num(0.0), num(12.0), atom("rbcorner")]),
                    list("linewidth", vec![num(0.15)]),
                ],
            ),
            "rect" => list(
                "rect",
                vec![
                    list("name", vec![quote(&format!("Rect{count}"))]),
                    list("start", vec![num(80.0), num(20.0), atom("rbcorner")]),
                    list("end", vec![num(10.0), num(5.0), atom("rbcorner")]),
                    list("linewidth", vec![num(0.15)]),
                ],
            ),
            "tbtext" => list(
                "tbtext",
                vec![
                    quote(&format!("Text {count}")),
                    list("name", vec![quote(&format!("Text{count}"))]),
                    list("pos", vec![num(50.0), num(10.0), atom("rbcorner")]),
                ],
            ),
            "polygon" => list(
                "polygon",
                vec![
                    list("name", vec![quote(&format!("Polygon{count}"))]),
                    list("pos", vec![num(40.), num(40.), atom("ltcorner")]),
                    list(
                        "pts",
                        [[-8., -4.], [8., -4.], [0., 8.]]
                            .map(|[x, y]| list("xy", vec![num(x), num(y)])),
                    ),
                ],
            ),
            other => return Err(format!("Unsupported drawing sheet item kind: {other}")),
        };
        self.append(node)
    }

    fn add_bitmap(&mut self, path: &Path) -> Result<usize, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let data = canvas::pictures::fileable(&bytes).ok_or("Choose a valid PNG or JPEG image")?;
        let [w, h] = canvas::pictures::size(&data).ok_or("Invalid image dimensions")?;
        let scale = (40. / w.max(h)).min(1.);
        let encoded = base64::engine::general_purpose::STANDARD.encode(data);
        self.append(list(
            "bitmap",
            vec![
                list(
                    "name",
                    vec![quote(&format!("Bitmap{}", self.items().len() + 1))],
                ),
                list("pos", vec![num(40.), num(40.), atom("ltcorner")]),
                list("scale", vec![num(scale)]),
                list(
                    "data",
                    encoded
                        .as_bytes()
                        .chunks(76)
                        .map(|line| quote(std::str::from_utf8(line).unwrap())),
                ),
            ],
        ))
    }

    fn append(&mut self, node: Sexpr) -> Result<usize, String> {
        self.checkpoint();
        let Sexpr::List(children) = &mut self.root else {
            return Err("Invalid root S-expression".into());
        };
        children.push(node);
        Ok(children.len() - 1)
    }

    pub fn duplicate_item(&mut self, root_idx: usize) -> Option<usize> {
        let cloned = self.root.items().get(root_idx)?.clone();
        if !matches!(
            cloned.key(),
            "rect" | "line" | "tbtext" | "polygon" | "bitmap"
        ) {
            return None;
        }
        self.checkpoint();
        let Sexpr::List(children) = &mut self.root else {
            return None;
        };
        children.insert(root_idx + 1, cloned);
        Some(root_idx + 1)
    }

    pub fn delete_item(&mut self, root_idx: usize) -> bool {
        let valid =
            self.root.items().get(root_idx).is_some_and(|n| {
                matches!(n.key(), "rect" | "line" | "tbtext" | "polygon" | "bitmap")
            });
        if !valid {
            return false;
        }
        self.checkpoint();
        if let Sexpr::List(children) = &mut self.root {
            children.remove(root_idx);
            true
        } else {
            false
        }
    }

    /// Updates a `tbtext`'s string value.
    pub fn set_item_text(&mut self, root_idx: usize, new_text: &str) -> bool {
        let is_tbtext = self
            .root
            .items()
            .get(root_idx)
            .is_some_and(|n| n.key() == "tbtext");
        if !is_tbtext {
            return false;
        }
        self.checkpoint();
        let Sexpr::List(children) = &mut self.root else {
            return false;
        };
        let Sexpr::List(item) = &mut children[root_idx] else {
            return false;
        };
        if item.len() >= 2 {
            item[1] = quote(new_text);
        } else {
            item.push(quote(new_text));
        }
        true
    }

    /// Updates `(pos ...)` or `(start ...)` (when `is_end == false`) or `(end ...)` (when `is_end == true`).
    pub fn set_item_xy(
        &mut self,
        root_idx: usize,
        is_end: bool,
        x: f64,
        y: f64,
        corner: Option<&str>,
    ) -> bool {
        if !x.is_finite() || !y.is_finite() {
            return false;
        }
        let kind = match self.root.items().get(root_idx) {
            Some(n) => n.key().to_owned(),
            None => return false,
        };
        let tag = if is_end {
            "end"
        } else if kind == "tbtext" || kind == "polygon" || kind == "bitmap" {
            "pos"
        } else {
            "start"
        };
        self.checkpoint();
        let Sexpr::List(children) = &mut self.root else {
            return false;
        };
        let Sexpr::List(item) = &mut children[root_idx] else {
            return false;
        };
        let mut args = vec![num(x), num(y)];
        if let Some(c) = corner.filter(|s| !s.is_empty()) {
            args.push(atom(c));
        }
        let replacement = list(tag, args);
        if let Some(existing) = item.iter_mut().find(|n| n.key() == tag) {
            *existing = replacement;
        } else {
            item.push(replacement);
        }
        true
    }

    /// Updates `(linewidth ...)` on an item.
    pub fn set_item_linewidth(&mut self, root_idx: usize, width: f64) -> bool {
        if !width.is_finite() || width < 0.0 {
            return false;
        }
        if self.root.items().get(root_idx).is_none() {
            return false;
        }
        self.checkpoint();
        let Sexpr::List(children) = &mut self.root else {
            return false;
        };
        let Sexpr::List(item) = &mut children[root_idx] else {
            return false;
        };
        let new_node = list("linewidth", vec![num(width)]);
        if let Some(existing) = item.iter_mut().find(|n| n.key() == "linewidth") {
            *existing = new_node;
        } else {
            item.push(new_node);
        }
        true
    }

    /// Builds a GPU 2D `canvas::Scene` preview of this drawing sheet on `paper` (e.g. `"A4"`).
    pub fn preview_scene(&self, paper: &str) -> (Scene, [f64; 4]) {
        self.preview(paper, "", self.root.clone(), None)
    }

    fn preview(
        &self,
        paper: &str,
        vars: &str,
        root: Sexpr,
        prior: Option<&Scene>,
    ) -> (Scene, [f64; 4]) {
        let mut variables: HashMap<String, String> = vars
            .split(';')
            .filter_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (!k.trim().is_empty()).then(|| (k.trim().to_owned(), v.trim().to_owned()))
            })
            .collect();
        let mut settings = PageSettings::default();
        settings.paper = paper.to_owned();
        settings.title = variables
            .remove("TITLE")
            .unwrap_or_else(|| "Sample Drawing Title".into());
        settings.rev = variables.remove("REVISION").unwrap_or_else(|| "1.0".into());
        settings.date = variables
            .remove("ISSUE_DATE")
            .unwrap_or_else(|| "2026-12-25".into());
        settings.company = variables
            .remove("COMPANY")
            .unwrap_or_else(|| "Backplane".into());
        let layout = Arc::new(Layout {
            template: Some(Template::for_preview(root, prior)),
            project: "SampleProject".into(),
            file: self
                .path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "sheet.kicad_wks".into()),
            path: "/".into(),
            page: "1".into(),
            count: "1".into(),
            variables,
        });
        let mut scene = Scene::new(Vec::new());
        scene.draw_page(&layout, &settings, true);
        let (w, h) = settings.dimensions_mm();
        (scene, [-5.0, -5.0, w + 5.0, h + 5.0])
    }
}

fn parse_xy_corner(node: Option<&Sexpr>) -> (Option<f64>, Option<f64>, Option<String>) {
    let Some(n) = node else {
        return (None, None, None);
    };
    let x = n.num(0);
    let y = n.num(1);
    let corner = n.items().get(3).map(Sexpr::text).filter(|s| !s.is_empty());
    (x, y, corner)
}

// ---- GPUI Interactive Drawing Sheet Editor View

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PropField {
    Text,
    PosX,
    PosY,
    EndX,
    EndY,
    LineWidth,
    Scale,
    Rotation,
    Variables,
}

#[derive(Clone, Copy, Debug)]
enum Grip {
    Anchor(usize),
    Vertex(usize, usize),
    Corner(usize, usize),
}

type Point = [f64; 2];

fn rotate([x, y]: Point, angle: f64) -> Point {
    let (s, c) = angle.to_radians().sin_cos();
    [c * x - s * y, s * x + c * y]
}

fn handles(item: &Sexpr, frame: [f64; 4]) -> Vec<(Grip, Point)> {
    let mut out = vec![];
    let mut origin = None;
    for (i, p) in item.items().iter().enumerate() {
        if !matches!(p.key(), "pos" | "start" | "end") {
            continue;
        }
        let (Some(x), Some(y)) = (p.num(0), p.num(1)) else {
            continue;
        };
        let at = anchored(frame, &p.arg(2), [x, y]);
        if p.key() == "pos" {
            origin = Some(at);
        }
        out.push((Grip::Anchor(i), at));
    }
    if item.key() == "rect"
        && let [(Grip::Anchor(a), p), (Grip::Anchor(b), q)] = out[..]
    {
        out.extend([
            (Grip::Corner(a, b), [p[0], q[1]]),
            (Grip::Corner(b, a), [q[0], p[1]]),
        ]);
    }
    if item.key() == "polygon"
        && let Some([x, y]) = origin
    {
        let angle = item
            .get("rotate")
            .and_then(|p| p.num(0))
            .unwrap_or_default();
        for (i, pts) in item
            .items()
            .iter()
            .enumerate()
            .filter(|(_, p)| p.key() == "pts")
        {
            for (j, p) in pts
                .items()
                .iter()
                .enumerate()
                .filter(|(_, p)| p.key() == "xy")
            {
                if let (Some(u), Some(v)) = (p.num(0), p.num(1)) {
                    let [dx, dy] = rotate([u, v], -angle);
                    out.push((Grip::Vertex(i, j), [x + dx, y + dy]));
                }
            }
        }
    }
    out
}

impl Grip {
    // Deltas preserve independent corner anchors and the original click offset.
    fn moved(self, item: &Sexpr, [dx, dy]: Point) -> Sexpr {
        let mut next = item.clone();
        let mut shift = |idx: usize, axis: usize, amount: f64| {
            let p = &mut next.items_mut()[idx];
            let sign = match (axis, p.arg(2).as_str()) {
                (0, "ltcorner" | "lbcorner") | (1, "ltcorner" | "rtcorner") => 1.,
                _ => -1.,
            };
            if amount != 0. {
                p.items_mut()[axis + 1] = num(p.num(axis).unwrap() + sign * amount);
            }
        };
        match self {
            Self::Anchor(i) | Self::Corner(i, _) => {
                shift(i, 0, dx);
                shift(if let Self::Corner(_, j) = self { j } else { i }, 1, dy);
            }
            Self::Vertex(i, j) => {
                let angle = item
                    .get("rotate")
                    .and_then(|p| p.num(0))
                    .unwrap_or_default();
                let [u, v] = rotate([dx, dy], angle);
                let point = &mut next.items_mut()[i].items_mut()[j];
                *point = list(
                    "xy",
                    vec![
                        num(point.num(0).unwrap() + u),
                        num(point.num(1).unwrap() + v),
                    ],
                );
            }
        }
        next
    }
}

const PREVIEW_PAPERS: [&str; 4] = ["A4", "A3", "USLetter", "A5"];

pub struct WksEditorView {
    doc: WksDocument,
    paper: &'static str,
    scene: Scene,
    bounds: [f64; 4],
    viewport: Viewport,
    theme: Theme,
    focus: FocusHandle,
    selected: Option<usize>,                      // root_idx
    editing: Option<(PropField, String, TextBox)>, // (field, original, current)
    drawn: Rc<RefCell<Option<(GpuiPoint<Pixels>, gpui::ShapedLine)>>>,
    ime_marked_utf16: usize,
    dragging: Option<[f64; 2]>,
    pulling: Option<(Grip, Point, Sexpr)>,
    variables: String,
    message: Option<String>,
}

impl EventEmitter<WksEditorEvent> for WksEditorView {}

impl Focusable for WksEditorView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl WksEditorView {
    pub fn open(path: PathBuf, cx: &mut Context<Self>) -> Result<Self, String> {
        let doc = WksDocument::open(path)?;
        Ok(Self::from_doc(doc, cx))
    }

    pub fn open_entity(path: PathBuf, cx: &mut App) -> Result<gpui::Entity<Self>, String> {
        let doc = WksDocument::open(path)?;
        Ok(cx.new(|cx| Self::from_doc(doc, cx)))
    }

    pub fn new_blank(path: PathBuf, cx: &mut Context<Self>) -> Self {
        Self::from_doc(WksDocument::new_blank(path), cx)
    }

    fn from_doc(doc: WksDocument, cx: &mut Context<Self>) -> Self {
        let paper = "A4";
        let (scene, bounds) = doc.preview_scene(paper);
        let mut viewport = Viewport::default();
        viewport.fit(bounds);
        let selected = doc.items().first().map(|it| it.root_idx);
        Self {
            doc,
            paper,
            scene,
            bounds,
            viewport,
            theme: Theme::default(),
            focus: cx.focus_handle(),
            selected,
            editing: None,
            drawn: Default::default(),
            ime_marked_utf16: 0,
            dragging: None,
            pulling: None,
            variables: String::new(),
            message: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.doc.path
    }

    pub fn title(&self) -> String {
        let base = self
            .doc
            .path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Drawing Sheet".into());
        if self.is_unsaved() {
            format!("{base} *")
        } else {
            base
        }
    }

    pub fn is_unsaved(&self) -> bool {
        self.doc.is_unsaved()
            || self
                .editing
                .as_ref()
                .is_some_and(|(field, orig, cur)| *field != PropField::Variables && orig != &cur.text)
            || self.pulling.is_some()
    }

    pub fn save(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.commit_edit()?;
        self.end_drag();
        self.doc.save()?;
        self.message = Some("Saved".into());
        cx.emit(WksEditorEvent::Saved(self.doc.path.clone()));
        cx.notify();
        Ok(())
    }

    pub fn set_theme(&mut self, theme: Theme, cx: &mut Context<Self>) {
        self.theme = theme;
        cx.notify();
    }

    fn refresh_scene(&mut self) {
        let vars = match &self.editing {
            Some((PropField::Variables, _, draft)) => &draft.text,
            _ => &self.variables,
        };
        let mut root = self.doc.root.clone();
        if let Some(i) = self.selected
            && let Some(item) = root.items_mut().get_mut(i)
        {
            if let Some((_, _, preview)) = &self.pulling {
                *item = preview.clone();
            } else if let Some((PropField::Text, _, text)) = &self.editing
                && item.key() == "tbtext"
                && item.items().len() > 1
            {
                item.items_mut()[1] = quote(&text.text);
            }
        }
        let (scene, bounds) = self.doc.preview(self.paper, vars, root, Some(&self.scene));
        self.scene = scene;
        self.bounds = bounds;
    }

    fn closest_grip(&self, at: Point) -> Option<Grip> {
        let radius = 8. / self.viewport.px_per_mm();
        self.grips()
            .into_iter()
            .rev()
            .map(|(grip, p)| (grip, (p[0] - at[0]).hypot(p[1] - at[1])))
            .filter(|(_, d)| *d <= radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(grip, _)| grip)
    }

    fn grips(&self) -> Vec<(Grip, Point)> {
        let Some(item) = self.selected.and_then(|i| self.doc.root.items().get(i)) else {
            return vec![];
        };
        let mut settings = PageSettings::default();
        settings.paper = self.paper.into();
        handles(
            self.pulling.as_ref().map_or(item, |(_, _, n)| n),
            margins(&self.doc.root, &settings),
        )
    }

    fn end_drag(&mut self) {
        self.dragging = None;
        if let Some((_, _, item)) = self.pulling.take()
            && let Some(i) = self.selected
            && self.doc.root.items().get(i).is_some_and(|n| n != &item)
        {
            self.doc.checkpoint();
            self.doc.root.items_mut()[i] = item;
            self.refresh_scene();
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.end_drag();
        cx.notify();
    }

    fn import_bitmap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.commit_edit().is_err() {
            cx.notify();
            return;
        }
        let answer = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Add bitmap".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = match answer.await {
                Ok(Ok(Some(paths))) => paths
                    .into_iter()
                    .next()
                    .ok_or("No image selected".to_string()),
                Ok(Ok(None)) => return,
                _ => Err("Image picker unavailable".into()),
            };
            let _ = this.update(cx, |this, cx| {
                match result.and_then(|p| this.doc.add_bitmap(&p)) {
                    Ok(i) => {
                        this.selected = Some(i);
                        this.refresh_scene();
                        this.message = None;
                    }
                    Err(e) => this.message = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fit(&mut self, cx: &mut Context<Self>) {
        self.viewport.fit(self.bounds);
        cx.notify();
    }

    fn commit_edit(&mut self) -> Result<(), String> {
        self.ime_marked_utf16 = 0;
        let Some((field, orig, raw)) = self.editing.as_ref()
            .map(|(f, orig, edit)| (*f, orig.clone(), edit.text.clone())) else {
            return Ok(());
        };
        if field == PropField::Variables {
            self.editing = None;
            self.variables = raw;
            self.refresh_scene();
            return Ok(());
        }
        if orig == raw {
            self.editing = None;
            return Ok(());
        }
        let Some(idx) = self.selected else {
            self.editing = None;
            return Ok(());
        };
        let Some(item) = self.doc.items().into_iter().find(|it| it.root_idx == idx) else {
            self.editing = None;
            return Ok(());
        };
        let changed = match field {
            PropField::Variables => unreachable!(),
            PropField::Text => self.doc.set_item_text(idx, &raw),
            PropField::Scale | PropField::Rotation => {
                let value = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.checkpoint();
                self.doc.root.items_mut()[idx].set(list(
                    if field == PropField::Scale { "scale" } else { "rotate" },
                    vec![num(value)],
                ));
                true
            }
            PropField::PosX => {
                let x = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.set_item_xy(
                    idx,
                    false,
                    x,
                    item.pos_y.unwrap_or(0.0),
                    item.pos_corner.as_deref(),
                )
            }
            PropField::PosY => {
                let y = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.set_item_xy(
                    idx,
                    false,
                    item.pos_x.unwrap_or(0.0),
                    y,
                    item.pos_corner.as_deref(),
                )
            }
            PropField::EndX => {
                let x = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.set_item_xy(
                    idx,
                    true,
                    x,
                    item.end_y.unwrap_or(0.0),
                    item.end_corner.as_deref(),
                )
            }
            PropField::EndY => {
                let y = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.set_item_xy(
                    idx,
                    true,
                    item.end_x.unwrap_or(0.0),
                    y,
                    item.end_corner.as_deref(),
                )
            }
            PropField::LineWidth => {
                let w = match parse_wks_prop_f64(field, &raw) {
                    Ok(v) => v,
                    Err(msg) => {
                        self.message = Some(msg.clone());
                        return Err(msg);
                    }
                };
                self.doc.set_item_linewidth(idx, w)
            }
        };
        self.editing = None;
        self.message = None;
        if changed {
            self.refresh_scene();
        }
        Ok(())
    }

    fn point_in_field(&mut self, field: PropField, x: Pixels, extend: bool, whole: bool) {
        if let Some((active, _, edit)) = &mut self.editing
            && *active == field
            && let Some((from, line)) = self.drawn.borrow().as_ref()
            && line.text.as_ref() == edit.text
        {
            if whole {
                edit.key("a", true, false, None);
            } else {
                edit.go(line.closest_index_for_x(x - from.x), extend);
            }
        }
    }

    fn key(&mut self, e: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let ctrl = m.secondary();
        if self.pulling.is_some() {
            if e.keystroke.key == "escape" {
                self.pulling = None;
                self.refresh_scene();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if let Some((_, _, text)) = &mut self.editing {
            match e.keystroke.key.as_str() {
                "escape" => {
                    self.editing = None;
                    self.ime_marked_utf16 = 0;
                    self.message = None;
                }
                "enter" => {
                    self.ime_marked_utf16 = 0;
                    let _ = self.commit_edit();
                }
                "s" if ctrl => {
                    self.ime_marked_utf16 = 0;
                    if let Err(err) = self.save(cx) {
                        self.message = Some(err);
                    }
                }
                key => {
                    let typed = e.keystroke.key_char.as_deref()
                        .filter(|_| !m.control && !m.alt && !m.platform && !m.function)
                        .map(filter_wks_input).filter(|t| !t.is_empty());
                    match text.key(key, ctrl, m.shift, typed.as_deref()) {
                        Some(Clip::Copy(t)) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(t)),
                        Some(Clip::Paste) => {
                            if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                                replace_property_text(text, None, &t);
                            }
                        }
                        None => {}
                    }
                }
            }
            self.refresh_scene();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if ctrl {
            match e.keystroke.key.as_str() {
                "s" => {
                    if let Err(err) = self.save(cx) {
                        self.message = Some(err);
                        cx.notify();
                    }
                }
                "z" if m.shift => {
                    if self.doc.redo() {
                        self.refresh_scene();
                        cx.notify();
                    }
                }
                "z" => {
                    if self.doc.undo() {
                        self.refresh_scene();
                        cx.notify();
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        if m.control || m.alt || m.platform || m.function {
            return;
        }
        match e.keystroke.key.as_str() {
            "home" | "f" => self.fit(cx),
            "delete" | "backspace" => {
                if let Some(idx) = self.selected {
                    if self.doc.delete_item(idx) {
                        self.selected = self.doc.items().first().map(|it| it.root_idx);
                        self.refresh_scene();
                        cx.notify();
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn parse_wks_prop_f64(field: PropField, raw: &str) -> Result<f64, String> {
    let value = raw
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Invalid numeric value: {}", raw.trim()))?;
    match field {
        PropField::Scale if !(0.000001..=1000.0).contains(&value) => {
            Err("Enter a scale between 0.000001 and 1000".into())
        }
        PropField::LineWidth if value < 0.0 => Err("Line width must be non-negative".into()),
        _ => Ok(value),
    }
}

fn filter_wks_input(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn replace_property_text(edit: &mut TextBox, range: Option<std::ops::Range<usize>>, raw: &str) -> bool {
    let clean = filter_wks_input(raw);
    if clean.is_empty() && (!raw.is_empty() || range.is_none()) {
        return false;
    }
    edit.replace_utf16_range(range, &clean);
    true
}

impl EntityInputHandler for WksEditorView {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        actual: &mut Option<std::ops::Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (_, _, edit) = self.editing.as_ref()?;
        let (text, adjusted) = edit.text_for_utf16_range(range);
        *actual = Some(adjusted);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        self.editing
            .as_ref()
            .map(|(_, _, edit)| edit.utf16_selection())
    }

    fn marked_text_range(
        &self,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        (self.editing.is_some() && self.ime_marked_utf16 > 0).then(|| 0..self.ime_marked_utf16)
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_mark = self.ime_marked_utf16 != 0;
        self.ime_marked_utf16 = 0;
        if let Some((_, _, edit)) = &mut self.editing
            && replace_property_text(edit, range, text)
        {
            self.refresh_scene();
            cx.notify();
        } else if had_mark {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<std::ops::Range<usize>>,
        text: &str,
        _: Option<std::ops::Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing.is_some() {
            self.ime_marked_utf16 = text.encode_utf16().count();
            cx.notify();
        } else if self.ime_marked_utf16 != 0 {
            self.ime_marked_utf16 = 0;
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _: std::ops::Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (_, _, edit) = self.editing.as_ref()?;
        let mut at = element_bounds.origin;
        if let Some((from, line)) = self.drawn.borrow().as_ref() {
            at.x = from.x + line.x_for_index(edit.caret);
        }
        Some(Bounds::new(at, size(px(1.), px(16.))))
    }

    fn character_index_for_point(
        &mut self,
        _: GpuiPoint<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for WksEditorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let radius = 5. / self.viewport.px_per_mm();
        self.scene.overlay = self
            .grips()
            .into_iter()
            .map(|(g, p)| canvas::Item {
                id: 0,
                layer: 0,
                color: if matches!(g, Grip::Vertex(..)) {
                    0xffa333ff
                } else {
                    0x159cffff
                },
                shape: canvas::Shape::Circle(
                    p,
                    if matches!(g, Grip::Vertex(..)) {
                        radius * 0.75
                    } else {
                        radius
                    },
                    0.,
                ),
            })
            .collect();
        let items = self.doc.items();
        let selected_item = self
            .selected
            .and_then(|idx| items.iter().find(|it| it.root_idx == idx).cloned());

        let tool_btn = |id: &'static str, glyph: Icon, label: &'static str, tip: &'static str| {
            div()
                .id(id)
                .px_2()
                .py(px(3.))
                .flex()
                .items_center()
                .gap(px(4.))
                .flex_shrink_0()
                .whitespace_nowrap()
                .cursor_pointer()
                .bg(t.raise())
                .border_1()
                .border_color(t.line())
                .text_size(px(11.))
                .text_color(t.text())
                .hover(move |s| s.bg(t.hover()))
                .tooltip(tooltip(tip, None, t))
                .child(icon(glyph).size(px(13.)).text_color(t.accent()))
                .child(label)
        };

        let item_rows: Vec<_> = items
            .iter()
            .map(|it| {
                let idx = it.root_idx;
                let active = self.selected == Some(idx);
                let subtitle = it.text.clone().unwrap_or_else(|| it.name.clone());
                div()
                    .id(("wks-item", idx))
                    .w_full()
                    .px_2()
                    .py(px(4.))
                    .cursor_pointer()
                    .bg(if active { t.active() } else { t.bg() })
                    .border_b_1()
                    .border_color(t.line())
                    .hover(move |s| s.bg(t.hover()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window);
                        if this.commit_edit().is_err() {
                            cx.notify();
                            return;
                        }
                        this.selected = Some(idx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(if active { t.accent() } else { t.text() })
                            .child(SharedString::from(format!("{} {}", it.kind, it.name))),
                    )
                    .when(!subtitle.is_empty() && subtitle != it.name, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(t.faint())
                                .child(SharedString::from(subtitle)),
                        )
                    })
            })
            .collect();

        let editing = &self.editing;
        let drawn = self.drawn.clone();
        let ime_focus_base = self.focus.clone();
        let ime_entity_base = cx.entity();
        let prop_row = |id_tag: &'static str,
                        field: PropField,
                        label: &'static str,
                        val: String,
                        cx: &mut Context<Self>| {
            let active = editing.as_ref().is_some_and(|(f, _, _)| *f == field);
            let shown = if active { "\u{a0}".to_owned() } else { val.clone() };
            let drawn = drawn.clone();
            let ime_focus = ime_focus_base.clone();
            let ime_entity = ime_entity_base.clone();
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_size(px(10.)).text_color(t.dim()).child(label))
                .child(
                    div()
                        .id(id_tag)
                        .relative()
                        .w(px(130.))
                        .px_2()
                        .py(px(2.))
                        .cursor_text()
                        .bg(t.bg())
                        .border_1()
                        .border_color(if active { t.accent() } else { t.line() })
                        .text_size(px(10.))
                        .text_color(t.text())
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(SharedString::from(shown))
                        .when(active, |d| {
                            let edit = editing.as_ref().unwrap().2.clone();
                            d.child(
                                gpui::canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, cx| {
                                        edit.draw_edit(bounds, &t, &drawn, window, cx);
                                        window.handle_input(
                                            &ime_focus,
                                            ElementInputHandler::new(bounds, ime_entity.clone()),
                                            cx,
                                        );
                                    },
                                )
                                .absolute()
                                .inset_0(),
                            )
                        })
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            this.focus.focus(window);
                            if active {
                                this.point_in_field(field, e.position.x, e.modifiers.shift, e.click_count > 1);
                            } else if this.commit_edit().is_ok() {
                                this.editing = Some((field, val.clone(), TextBox::line(val.clone())));
                                *this.drawn.borrow_mut() = None;
                            }
                            cx.notify();
                        }))
                        .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                            if active && e.pressed_button == Some(MouseButton::Left) {
                                this.point_in_field(field, e.position.x, true, false);
                                cx.notify();
                            }
                        })),
                )
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg())
            .text_color(t.text())
            .text_size(px(12.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .bg(t.panel())
                    .border_b_1()
                    .border_color(t.line())
                    .flex_wrap()
                    .child(icon(Icon::Sheet).size(px(14.)).text_color(t.accent()))
                    .child(SharedString::from(self.title()))
                    .child(div().flex_1())
                    .children(PREVIEW_PAPERS.into_iter().enumerate().map(|(i, p)| {
                        let sel = self.paper == p;
                        div()
                            .id(("wks-paper", i))
                            .px(px(5.))
                            .py(px(2.))
                            .cursor_pointer()
                            .bg(if sel { t.active() } else { t.raise() })
                            .border_1()
                            .border_color(if sel { t.accent() } else { t.line() })
                            .text_size(px(10.))
                            .child(p)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.paper = p;
                                this.refresh_scene();
                                this.viewport.fit(this.bounds);
                                cx.notify();
                            }))
                    }))
                    .child(
                        tool_btn(
                            "wks-add-line",
                            Icon::Line,
                            "+Line",
                            "Add drawing sheet line",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.commit_edit().is_err() {
                                cx.notify();
                                return;
                            }
                            if let Ok(idx) = this.doc.add_item("line") {
                                this.selected = Some(idx);
                                this.refresh_scene();
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        tool_btn(
                            "wks-add-rect",
                            Icon::Rectangle,
                            "+Rect",
                            "Add drawing sheet rectangle",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.commit_edit().is_err() {
                                cx.notify();
                                return;
                            }
                            if let Ok(idx) = this.doc.add_item("rect") {
                                this.selected = Some(idx);
                                this.refresh_scene();
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        tool_btn("wks-add-text", Icon::Text, "+Text", "Add title block text")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.commit_edit().is_err() {
                                    cx.notify();
                                    return;
                                }
                                if let Ok(idx) = this.doc.add_item("tbtext") {
                                    this.selected = Some(idx);
                                    this.refresh_scene();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        tool_btn(
                            "wks-poly",
                            Icon::Line,
                            "+Polygon",
                            "Drag orange points to shape the polygon",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.commit_edit().is_err() {
                                cx.notify();
                                return;
                            }
                            if let Ok(i) = this.doc.add_item("polygon") {
                                this.selected = Some(i);
                                this.refresh_scene();
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        tool_btn("wks-bitmap", Icon::Image, "+Bitmap", "Embed PNG or JPEG")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.import_bitmap(window, cx)),
                            ),
                    )
                    .child(
                        tool_btn("wks-fit", Icon::Refresh, "Fit", "Fit sheet to view (F)")
                            .on_click(cx.listener(|this, _, _, cx| this.fit(cx))),
                    )
                    .child(
                        tool_btn(
                            "wks-save",
                            Icon::Save,
                            "Save",
                            "Save drawing sheet (Ctrl+S)",
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Err(err) = this.save(cx) {
                                this.message = Some(err);
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .child(
                        div()
                            .id("wks-canvas")
                            .flex_1()
                            .min_w_0()
                            .size_full()
                            .on_scroll_wheel(cx.listener(|this, e: &ScrollWheelEvent, _, cx| {
                                if this.pulling.is_some() {
                                    return;
                                }
                                let dy = match e.delta {
                                    ScrollDelta::Pixels(p) => f32::from(p.y) as f64,
                                    ScrollDelta::Lines(l) => (l.y as f64) * 24.0,
                                };
                                let factor = if dy > 0.0 { 1.15 } else { 1.0 / 1.15 };
                                this.viewport.zoom(e.position, factor);
                                cx.notify();
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                                    this.focus.focus(window);
                                    if this.commit_edit().is_err() {
                                        cx.notify();
                                        return;
                                    }
                                    let at = this.viewport.pointer(e.position);
                                    if let Some(i) = this.selected
                                        && let Some(grip) = this.closest_grip(at)
                                    {
                                        this.pulling =
                                            Some((grip, at, this.doc.root.items()[i].clone()));
                                        return cx.notify();
                                    }
                                    this.dragging = Some([
                                        f32::from(e.position.x) as f64,
                                        f32::from(e.position.y) as f64,
                                    ]);
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                                let cur = [
                                    f32::from(e.position.x) as f64,
                                    f32::from(e.position.y) as f64,
                                ];
                                let at = this.viewport.pointer(e.position);
                                if let Some((grip, start, item)) = &mut this.pulling
                                    && let Some(i) = this.selected
                                {
                                    *item = grip.moved(
                                        &this.doc.root.items()[i],
                                        [at[0] - start[0], at[1] - start[1]],
                                    );
                                    this.refresh_scene();
                                }
                                if let Some(prev) = this.dragging {
                                    this.viewport.pan([cur[0] - prev[0], cur[1] - prev[1]]);
                                    this.dragging = Some(cur);
                                }
                                cx.notify();
                            }))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
                            .child(canvas::render_themed(
                                &self.viewport,
                                &self.scene,
                                &self.theme,
                            )),
                    )
                    .child(
                        div()
                            .w(px(260.))
                            .min_h_0()
                            .overflow_hidden()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .bg(t.bg())
                            .border_l_1()
                            .border_color(t.line())
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py(px(5.))
                                    .bg(t.panel())
                                    .border_b_1()
                                    .border_color(t.line())
                                    .text_size(px(10.))
                                    .text_color(t.faint())
                                    .child(SharedString::from(format!("ITEMS ({})", items.len()))),
                            )
                            .child(
                                div()
                                    .id("wks-items-list")
                                    .flex_1()
                                    .min_h(px(140.))
                                    .overflow_y_scroll()
                                    .flex()
                                    .flex_col()
                                    .children(item_rows),
                            )
                            .child(
                                div()
                                    .p_2()
                                    .bg(t.panel())
                                    .child(prop_row(
                                        "wks-vars",
                                        PropField::Variables,
                                        "Preview variables",
                                        self.variables.clone(),
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(10.))
                                            .text_color(t.dim())
                                            .child("KEY=value; TITLE=Example  •  Preview only"),
                                    ),
                            )
                            .when_some(selected_item, |d, it| {
                                let idx = it.root_idx;
                                let mut props = div()
                                    .flex_shrink_0()
                                    .p_2()
                                    .bg(t.panel())
                                    .border_t_1()
                                    .border_color(t.line())
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(10.))
                                                    .text_color(t.faint())
                                                    .child("PROPERTIES"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .id("wks-dup")
                                                            .px(px(4.))
                                                            .cursor_pointer()
                                                            .text_size(px(10.))
                                                            .text_color(t.accent())
                                                            .child("Dup")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if this.commit_edit().is_err() {
                                                                        cx.notify();
                                                                        return;
                                                                    }
                                                                    if let Some(new_idx) =
                                                                        this.doc.duplicate_item(idx)
                                                                    {
                                                                        this.selected =
                                                                            Some(new_idx);
                                                                        this.refresh_scene();
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .id("wks-del")
                                                            .px(px(4.))
                                                            .cursor_pointer()
                                                            .text_size(px(10.))
                                                            .text_color(t.warn())
                                                            .child("Del")
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if this.commit_edit().is_err() {
                                                                        cx.notify();
                                                                        return;
                                                                    }
                                                                    if this.doc.delete_item(idx) {
                                                                        this.selected = this
                                                                            .doc
                                                                            .items()
                                                                            .first()
                                                                            .map(|x| x.root_idx);
                                                                        this.refresh_scene();
                                                                        cx.notify();
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    );
                                if it.kind == "bitmap" || it.kind == "polygon" {
                                    let scale = it.kind == "bitmap";
                                    let value = self.doc.root.items()[idx]
                                        .get(if scale { "scale" } else { "rotate" })
                                        .and_then(|n| n.num(0))
                                        .unwrap_or(if scale { 1. } else { 0. });
                                    props = props.child(prop_row(
                                        "wks-art",
                                        if scale {
                                            PropField::Scale
                                        } else {
                                            PropField::Rotation
                                        },
                                        if scale { "Scale" } else { "Rotation °" },
                                        value.to_string(),
                                        cx,
                                    ));
                                }
                                if let Some(txt) = it.text {
                                    props = props.child(prop_row(
                                        "wks-p-txt",
                                        PropField::Text,
                                        "Text",
                                        txt,
                                        cx,
                                    ));
                                }
                                if let Some(x) = it.pos_x {
                                    props = props.child(prop_row(
                                        "wks-p-px",
                                        PropField::PosX,
                                        "Start/Pos X",
                                        x.to_string(),
                                        cx,
                                    ));
                                }
                                if let Some(y) = it.pos_y {
                                    props = props.child(prop_row(
                                        "wks-p-py",
                                        PropField::PosY,
                                        "Start/Pos Y",
                                        y.to_string(),
                                        cx,
                                    ));
                                }
                                if let Some(x) = it.end_x {
                                    props = props.child(prop_row(
                                        "wks-p-ex",
                                        PropField::EndX,
                                        "End X",
                                        x.to_string(),
                                        cx,
                                    ));
                                }
                                if let Some(y) = it.end_y {
                                    props = props.child(prop_row(
                                        "wks-p-ey",
                                        PropField::EndY,
                                        "End Y",
                                        y.to_string(),
                                        cx,
                                    ));
                                }
                                if let Some(w) = it.linewidth {
                                    props = props.child(prop_row(
                                        "wks-p-lw",
                                        PropField::LineWidth,
                                        "Line width",
                                        w.to_string(),
                                        cx,
                                    ));
                                }
                                d.child(props)
                            }),
                    ),
            )
            .when_some(self.message.clone(), |d, msg| {
                d.child(
                    div()
                        .px_3()
                        .py_1()
                        .bg(t.panel())
                        .border_t_1()
                        .border_color(t.line())
                        .text_size(px(11.))
                        .text_color(t.dim())
                        .child(SharedString::from(msg)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_and_rotated_polygon_handles_keep_local_coordinates() {
        let frame = [10., 287., 10., 200.];
        let border =
            sexpr::parse("(rect (start 2 3 ltcorner) (end 4 5) (repeat 2) (incrx 2))").unwrap();
        let (g, pos) = handles(&border, frame)[2];
        assert_eq!(pos, [12., 195.]);
        let shifted = g.moved(&border, [1., 2.]);
        assert_eq!(
            shifted,
            sexpr::parse("(rect (start 3 3 ltcorner) (end 4 3) (repeat 2) (incrx 2))").unwrap()
        );
        let poly = sexpr::parse(
            "(polygon (pos 5 8 rtcorner) (rotate 90) (pts (xy 1 2) (xy 2 3) (xy 4 5)))",
        )
        .unwrap();
        let grips = handles(&poly, frame);
        assert_eq!(grips[1].1, [284., 17.]);
        let moved = grips[1].0.moved(&poly, [3., 2.]);
        assert_eq!(moved.get("pts").unwrap().xy("xy"), Some([-1., 5.]));
        assert_eq!(handles(&moved, frame)[1].1, [287., 19.]);
        assert_eq!(grips[0].0.moved(&poly, [1., 2.]).xy("pos"), Some([4., 10.]));
    }

    #[test]
    fn artwork_round_trip_and_preview_only_variables() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("art.kicad_wks");
        let png = tmp.path().join("logo.png");
        image::RgbaImage::from_pixel(20, 20, image::Rgba([20, 40, 60, 255]))
            .save(&png)
            .unwrap();
        let mut doc = WksDocument::new_blank(file.clone());
        let poly = doc.add_item("polygon").unwrap();
        let logo = doc.add_bitmap(&png).unwrap();
        assert!(doc.undo());
        assert_eq!(doc.root.items().len(), logo);
        assert!(doc.redo());
        let before = doc.to_file_string();
        doc.preview("A4", "TITLE=${TEST};TEST=Example", doc.root.clone(), None);
        assert_eq!(doc.to_file_string(), before);
        doc.save().unwrap();
        let reopened = WksDocument::open(file).unwrap();
        assert_eq!(reopened.root.items()[poly], doc.root.items()[poly]);
        let data = reopened.root.items()[logo].get("data").unwrap();
        let encoded: String = data.items().iter().skip(1).map(Sexpr::text).collect();
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(encoded)
                .unwrap(),
            std::fs::read(png).unwrap()
        );
    }

    #[test]
    fn wks_document_roundtrip_edit_undo_redo_and_checked_save() {
        let dir = std::env::temp_dir().join(format!("kb-wks-editor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("custom.kicad_wks");

        let mut doc = WksDocument::new_blank(file.clone());
        assert!(doc.is_unsaved());
        assert_eq!(doc.items().len(), 4);
        doc.save().unwrap();
        assert!(!doc.is_unsaved());

        // Reopen from disk, add a line, edit text, undo, redo, save.
        let mut reopened = WksDocument::open(file.clone()).unwrap();
        assert_eq!(reopened.items().len(), 4);
        let new_idx = reopened.add_item("tbtext").unwrap();
        assert!(reopened.is_unsaved());
        assert_eq!(reopened.items().len(), 5);
        assert!(reopened.set_item_text(new_idx, "Drawn by: Engineer"));
        assert!(reopened.set_item_xy(new_idx, false, 42.5, 12.0, Some("rbcorner")));
        assert!(reopened.undo()); // undoes xy
        assert!(reopened.redo()); // redoes xy
        let (_scene, bounds) = reopened.preview_scene("A4");
        assert!(reopened.to_file_string().contains("Drawn by: Engineer"));
        assert!((bounds[2] - 302.0).abs() < 1e-6);

        // External disk edit causes checked save to refuse clobbering.
        std::fs::write(&file, "(kicad_wks (version 20220228))\n").unwrap();
        let err = reopened.save().unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("changed")
                || err.to_ascii_lowercase().contains("disk"),
            "got: {err}"
        );

        // Independent end anchor (omitted => rbcorner) and repeat/incrx/incry metadata survive
        // start X edit, duplicate, save, and reopen.
        let rep_file = dir.join("repeat.kicad_wks");
        std::fs::write(
            &rep_file,
            "(kicad_wks (version 20220228) (rect (name \"Frame\") (start 0 0 ltcorner) (end 0 0) (repeat 2) (incrx 2) (incry 2)))\n",
        )
        .unwrap();
        let mut rep = WksDocument::open(rep_file.clone()).unwrap();
        let idx = rep.items()[0].root_idx;
        assert!(rep.set_item_xy(idx, false, 3.0, 0.0, Some("ltcorner")));
        let dup_idx = rep.duplicate_item(idx).unwrap();
        assert_eq!(rep.items().len(), 2);
        rep.save().unwrap();
        let rep2 = WksDocument::open(rep_file).unwrap();
        assert_eq!(rep2.items().len(), 2);
        let node = &rep2.root.items()[dup_idx];
        assert_eq!(node.get("repeat").and_then(|n| n.num(0)), Some(2.0));
        assert_eq!(node.get("incrx").and_then(|n| n.num(0)), Some(2.0));
        assert_eq!(node.get("incry").and_then(|n| n.num(0)), Some(2.0));
        assert_eq!(rep2.items()[1].end_corner, None);
        assert_eq!(rep2.items()[1].pos_x, Some(3.0));

        // new_blank first save must not clobber a file created in the meantime.
        let sentinel_file = dir.join("sentinel.kicad_wks");
        let mut blank = WksDocument::new_blank(sentinel_file.clone());
        std::fs::write(&sentinel_file, "SENTINEL").unwrap();
        assert!(blank.save().is_err());
        assert!(blank.is_unsaved());
        assert_eq!(std::fs::read_to_string(&sentinel_file).unwrap(), "SENTINEL");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn property_selection_replacement_and_undo() {
        let mut edit = TextBox::line("A😀B".into());
        edit.key("end", false, false, None);
        edit.key("left", false, false, None);
        edit.key("left", false, true, None);
        let selection = edit.utf16_selection();
        assert!(selection.reversed);
        assert_eq!(selection.range, 1..3);
        assert!(!replace_property_text(&mut edit, Some(1..3), "\r"));
        assert_eq!(edit.text, "A😀B");
        assert!(replace_property_text(&mut edit, Some(1..3), "C"));
        assert_eq!(edit.text, "ACB");
        edit.key("z", true, false, None);
        assert_eq!(edit.text, "A😀B");
        assert!(replace_property_text(&mut edit, Some(1..3), ""));
        assert_eq!(edit.text, "AB");
    }

    #[test]
    fn wks_ime_input_filter_strips_controls_and_preserves_unicode() {
        assert_eq!(filter_wks_input("Rev 1.0\r\n\t日本語"), "Rev 1.0日本語");
        assert_eq!(filter_wks_input("\x08\x1b"), "");
        // Invalid numeric drafts (like "1e" or out-of-range scale) must be rejected before commit/save.
        assert!(parse_wks_prop_f64(PropField::PosX, "1e").is_err());
        assert!(parse_wks_prop_f64(PropField::PosX, "NaN").is_err());
        assert!(parse_wks_prop_f64(PropField::Scale, "0").is_err());
        assert!(parse_wks_prop_f64(PropField::Scale, "2000").is_err());
        assert!(parse_wks_prop_f64(PropField::LineWidth, "-0.1").is_err());
        assert_eq!(parse_wks_prop_f64(PropField::PosX, "12.5").unwrap(), 12.5);
        assert_eq!(parse_wks_prop_f64(PropField::Scale, "1.5").unwrap(), 1.5);
    }
}
