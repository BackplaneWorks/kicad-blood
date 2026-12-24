//! Searchable KiCad Symbol Library Browser & Place Power quick-picker with live GPUI vector preview.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    App, Bounds, ContentMask, MouseButton, PathBuilder, Pixels, SharedString, Window, canvas, div,
    point, prelude::*, px, rgb,
};

use super::sexpr;
use crate::theme::Theme;
use crate::ui::icons::{Icon, icon};

/// Common power rails shown as one-click chips in Place Power mode.
pub const QUICK_POWER_RAILS: &[&str] = &[
    "GND",
    "GNDD",
    "GNDA",
    "+3V3",
    "+5V",
    "+12V",
    "+24V",
    "+1V8",
    "VBUS",
    "VCC",
    "VDD",
    "PWR_FLAG",
];

/// A discovered `.kicad_sym` library source (project-local or global KiCad install).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolLibrarySource {
    pub nickname: String,
    pub path: PathBuf,
    pub is_project: bool,
}

/// Lightweight searchable index entry for a single symbol in a `.kicad_sym` library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolSummary {
    pub lib_nickname: String,
    pub name: String,
    pub lib_id: String,
    pub reference: String,
    pub value: String,
    pub footprint: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    pub pin_count: usize,
    pub unit_count: u32,
    pub is_power: bool,
    pub source_file: PathBuf,
}

/// A pin ready for live vector preview rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct PreviewPin {
    pub at: [f64; 2],
    pub end: [f64; 2],
    pub name: String,
    pub number: String,
    pub pin_type: String,
}

/// Extracted 2D vector geometry for rendering a symbol preview in mm (Y-down screen coords).
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolPreviewGeometry {
    pub lines: Vec<([f64; 2], [f64; 2])>,
    pub rects: Vec<([f64; 2], [f64; 2])>,
    pub circles: Vec<([f64; 2], f64)>,
    pub pins: Vec<PreviewPin>,
    /// `[min_x, min_y, max_x, max_y]` in mm.
    pub bounds: [f64; 4],
}

impl Default for SymbolPreviewGeometry {
    fn default() -> Self {
        Self {
            lines: Vec::new(),
            rects: Vec::new(),
            circles: Vec::new(),
            pins: Vec::new(),
            bounds: [-5.0, -5.0, 5.0, 5.0],
        }
    }
}

/// Discover project-local and installed global KiCad `.kicad_sym` libraries.
pub fn discover_libraries(project_dir: Option<&Path>) -> Vec<SymbolLibrarySource> {
    let mut out = Vec::new();
    let mut seen_paths = BTreeSet::new();

    fn push_lib(
        out: &mut Vec<SymbolLibrarySource>,
        seen_paths: &mut BTreeSet<PathBuf>,
        nickname: String,
        path: PathBuf,
        is_project: bool,
    ) {
        if path.is_file() && seen_paths.insert(path.clone()) {
            out.push(SymbolLibrarySource {
                nickname,
                path,
                is_project,
            });
        }
    }

    if let Some(dir) = project_dir {
        // 1. Project sym-lib-table
        let table_path = dir.join("sym-lib-table");
        if let Ok(text) = std::fs::read_to_string(&table_path) {
            if let Ok(root) = sexpr::parse(&text) {
                for lib in root.all("lib") {
                    let Some(name) = lib.get("name").map(|n| n.arg(0)) else {
                        continue;
                    };
                    let Some(raw_uri) = lib.get("uri").map(|u| u.arg(0)) else {
                        continue;
                    };
                    let dir_str = dir.to_string_lossy();
                    let resolved = raw_uri
                        .replace("${KIPRJMOD}", &dir_str)
                        .replace("$(KIPRJMOD)", &dir_str);
                    if !resolved.contains("${") && !resolved.contains("$(") {
                        let p = PathBuf::from(&resolved);
                        let full = if p.is_absolute() { p } else { dir.join(p) };
                        push_lib(&mut out, &mut seen_paths, name, full, true);
                    }
                }
            }
        }
        // 2. Direct .kicad_sym files in project directory
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut locals: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "kicad_sym"))
                .collect();
            locals.sort();
            for p in locals {
                let nick = p
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                push_lib(&mut out, &mut seen_paths, nick, p, true);
            }
        }
    }

    // 3. Global KiCad symbol directories (env vars, standard installs, user KiCad clone)
    let mut search_dirs: Vec<PathBuf> = Vec::new();
    for var in ["KICAD10_SYMBOL_DIR", "KICAD9_SYMBOL_DIR", "KICAD_SYMBOL_DIR"] {
        if let Ok(v) = std::env::var(var) {
            search_dirs.push(PathBuf::from(v));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let home_path = PathBuf::from(&home);
        search_dirs.push(home_path.join("Documents/KiCad/kicad-symbols"));
        // Backplane bundled KiCad runtime symbols (newest first)
        let bp_kicad = home_path.join(".backplane-gpui-fresh/home/kicad");
        if let Ok(rd) = std::fs::read_dir(&bp_kicad) {
            let mut versions: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            versions.sort();
            versions.reverse();
            for ver in versions {
                let sym = ver.join("share/kicad/symbols");
                if sym.is_dir() {
                    search_dirs.push(sym);
                    break;
                }
            }
        }
    }
    search_dirs.push(PathBuf::from("/usr/share/kicad/symbols"));
    #[cfg(target_os = "macos")]
    search_dirs.push(PathBuf::from("/Applications/KiCad/KiCad.app/Contents/SharedSupport/symbols"));
    #[cfg(windows)]
    for version in ["10.99", "10.0", "9.0"] {
        search_dirs.push(PathBuf::from(format!("C:/Program Files/KiCad/{version}/share/kicad/symbols")));
    }

    let mut seen_nicks: BTreeSet<String> = out.iter().map(|s| s.nickname.clone()).collect();
    for dir in search_dirs {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "kicad_sym"))
            .collect();
        files.sort();
        for p in files {
            let nick = p
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            if seen_nicks.insert(nick.clone()) {
                push_lib(&mut out, &mut seen_paths, nick, p, false);
            }
        }
    }

    out
}

/// The symbols of these libraries, read four files at a time.
pub fn scan(libraries: &[SymbolLibrarySource]) -> Vec<SymbolSummary> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let work = || {
        let mut out = vec![];
        while let Some(lib) = libraries.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            out.extend(scan_library_file(&lib.nickname, &lib.path));
        }
        out
    };
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..libraries.len().min(4)).map(|_| s.spawn(work)).collect();
        threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
    })
}

/// Fast single-pass scanner over a `.kicad_sym` file to index all top-level symbols
/// without constructing a full S-expression AST for thousands of graphic strokes.
pub fn scan_library_file(nickname: &str, path: &Path) -> Vec<SymbolSummary> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    scan_library_str(nickname, path, &text)
}

pub fn scan_library_str(nickname: &str, path: &Path, text: &str) -> Vec<SymbolSummary> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut depth: i32 = 0;
    let mut current: Option<SymbolSummary> = None;

    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if i < bytes.len() {
                    i += 1;
                }
            }
            b'(' => {
                depth += 1;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                let kw_start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b')' | b'"')
                {
                    i += 1;
                }
                let kw = &text[kw_start..i];
                if depth == 2 && kw == "symbol" {
                    if let Some(prev) = current.take() {
                        out.push(prev);
                    }
                    if let Some((name, next_i)) = read_quoted(text, i) {
                        i = next_i;
                        let is_power = nickname.eq_ignore_ascii_case("power");
                        current = Some(SymbolSummary {
                            lib_nickname: nickname.to_string(),
                            lib_id: format!("{nickname}:{name}"),
                            value: name.clone(),
                            name,
                            reference: "U".to_string(),
                            footprint: String::new(),
                            description: String::new(),
                            keywords: String::new(),
                            datasheet: String::new(),
                            pin_count: 0,
                            unit_count: 1,
                            is_power,
                            source_file: path.to_path_buf(),
                        });
                    }
                } else if let Some(sym) = current.as_mut() {
                    if depth == 3 && kw == "power" {
                        sym.is_power = true;
                    } else if depth == 3 && kw == "property" {
                        if let Some((prop_k, after_k)) = read_quoted(text, i) {
                            if let Some((prop_v, after_v)) = read_quoted(text, after_k) {
                                i = after_v;
                                match prop_k.as_str() {
                                    "Reference" => {
                                        if prop_v.starts_with('#') {
                                            sym.is_power = true;
                                        }
                                        sym.reference = prop_v;
                                    }
                                    "Value" => sym.value = prop_v,
                                    "Footprint" => sym.footprint = prop_v,
                                    "Datasheet" => sym.datasheet = prop_v,
                                    "Description" | "ki_description" => {
                                        if sym.description.is_empty() || prop_k == "Description" {
                                            sym.description = prop_v;
                                        }
                                    }
                                    "ki_keywords" => sym.keywords = prop_v,
                                    _ => {}
                                }
                            }
                        }
                    } else if depth == 3 && kw == "symbol" {
                        if let Some((sub_name, after_sub)) = read_quoted(text, i) {
                            i = after_sub;
                            let mut parts = sub_name.rsplitn(3, '_');
                            let _style = parts.next();
                            if let Some(unit_n) = parts.next().and_then(|s| s.parse::<u32>().ok()) {
                                if unit_n > sym.unit_count {
                                    sym.unit_count = unit_n;
                                }
                            }
                        }
                    } else if depth == 4 && kw == "pin" {
                        sym.pin_count += 1;
                    }
                }
            }
            b')' => {
                if depth == 2 {
                    if let Some(done) = current.take() {
                        out.push(done);
                    }
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }

    if let Some(done) = current.take() {
        out.push(done);
    }
    out
}

fn read_quoted(text: &str, mut i: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    i += 1;
    let mut out = String::new();
    while i < bytes.len() && bytes[i] != b'"' {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            out.push(match bytes[i] {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                other => other as char,
            });
        } else {
            out.push(bytes[i] as char);
        }
        i += 1;
    }
    if i < bytes.len() {
        i += 1;
    }
    Some((out, i))
}

/// Extract vector geometry for one symbol from a `.kicad_sym` file (resolving `extends` if present).
pub fn extract_preview_geometry(
    path: &Path,
    symbol_name: &str,
    unit: u32,
) -> Result<SymbolPreviewGeometry, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    extract_preview_geometry_from_str(&text, symbol_name, unit)
}

pub fn extract_preview_geometry_from_str(
    text: &str,
    symbol_name: &str,
    unit: u32,
) -> Result<SymbolPreviewGeometry, String> {
    let root = sexpr::parse(text).map_err(|e| e.to_string())?;
    let mut sym = root
        .all("symbol")
        .find(|s| s.arg(0) == symbol_name)
        .ok_or_else(|| format!("Symbol {symbol_name} not found"))?;

    // Resolve single-level or multi-level `extends` inheritance.
    let mut hops = 0;
    while let Some(ext) = sym.get("extends") {
        let base_name = ext.arg(0);
        if let Some(base) = root.all("symbol").find(|s| s.arg(0) == base_name) {
            sym = base;
            hops += 1;
            if hops > 8 {
                break;
            }
        } else {
            break;
        }
    }

    let mut geom = SymbolPreviewGeometry {
        lines: Vec::new(),
        rects: Vec::new(),
        circles: Vec::new(),
        pins: Vec::new(),
        bounds: [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
    };

    let include_pt = |bounds: &mut [f64; 4], p: [f64; 2]| {
        bounds[0] = bounds[0].min(p[0]);
        bounds[1] = bounds[1].min(p[1]);
        bounds[2] = bounds[2].max(p[0]);
        bounds[3] = bounds[3].max(p[1]);
    };

    // KiCad symbol coordinates are Y-up; screen canvas is Y-down.
    let flip = |p: [f64; 2]| [p[0], -p[1]];

    for sub in sym.all("symbol") {
        let sub_name = sub.arg(0);
        let mut parts = sub_name.rsplitn(3, '_');
        let style = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        let u = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
        if (u != 0 && u != unit) || (style != 0 && style != 1) {
            continue;
        }

        for r in sub.all("rectangle") {
            if let (Some(a), Some(b)) = (r.xy("start"), r.xy("end")) {
                let a = flip(a);
                let b = flip(b);
                include_pt(&mut geom.bounds, a);
                include_pt(&mut geom.bounds, b);
                geom.rects.push((a, b));
            }
        }
        for c in sub.all("circle") {
            if let (Some(center), Some(radius)) =
                (c.xy("center"), c.get("radius").and_then(|r| r.num(0)))
            {
                let c_pt = flip(center);
                include_pt(&mut geom.bounds, [c_pt[0] - radius, c_pt[1] - radius]);
                include_pt(&mut geom.bounds, [c_pt[0] + radius, c_pt[1] + radius]);
                geom.circles.push((c_pt, radius));
            }
        }
        for poly in sub.all("polyline") {
            if let Some(pts_node) = poly.get("pts") {
                let pts: Vec<[f64; 2]> = pts_node
                    .all("xy")
                    .filter_map(|xy| Some(flip([xy.num(0)?, xy.num(1)?])))
                    .collect();
                for pair in pts.windows(2) {
                    include_pt(&mut geom.bounds, pair[0]);
                    include_pt(&mut geom.bounds, pair[1]);
                    geom.lines.push((pair[0], pair[1]));
                }
            }
        }
        for pin in sub.all("pin") {
            let Some(at_raw) = pin.xy("at") else {
                continue;
            };
            let angle = pin.get("at").and_then(|a| a.num(2)).unwrap_or(0.0);
            let len = pin.get("length").and_then(|l| l.num(0)).unwrap_or(2.54);
            let (s, c) = angle.to_radians().sin_cos();
            let at = flip(at_raw);
            let end = [at[0] + len * c, at[1] - len * s];
            include_pt(&mut geom.bounds, at);
            include_pt(&mut geom.bounds, end);
            geom.pins.push(PreviewPin {
                at,
                end,
                name: pin.get("name").map(|n| n.arg(0)).unwrap_or_default(),
                number: pin.get("number").map(|n| n.arg(0)).unwrap_or_default(),
                pin_type: pin.arg(0),
            });
        }
    }

    if !geom.bounds[0].is_finite() {
        geom.bounds = [-5.0, -5.0, 5.0, 5.0];
    }
    Ok(geom)
}

/// Interactive state for the Place Symbol / Place Power browser modal.
#[derive(Debug, Clone, Default)]
pub struct SymbolBrowserState {
    pub is_open: bool,
    pub power_only: bool,
    pub query: String,
    pub selected_idx: usize,
    pub selected_unit: u32,
    pub libraries: Vec<SymbolLibrarySource>,
    pub symbols: Vec<SymbolSummary>,
    pub preview: Option<SymbolPreviewGeometry>,
    pub preview_lib_id: Option<String>,
    /// Libraries are still being read in the background.
    pub reading: bool,
    /// The parts to give another symbol, as they are called, instead of placing a new one.
    pub change: Option<String>,
}

impl SymbolBrowserState {
    /// Index the project's own libraries anew, as they may have been edited, and the commonest of
    /// KiCad's. Gives the rest, for `scan` to read in the background and `add` to add.
    pub fn load_libraries(&mut self, project_dir: Option<&Path>) -> Vec<SymbolLibrarySource> {
        self.libraries = discover_libraries(project_dir);
        let known: BTreeSet<PathBuf> = self.symbols.iter().map(|s| s.source_file.clone()).collect();
        let (now, rest): (Vec<_>, Vec<_>) = self.libraries.iter().cloned().partition(|l| l.is_project || matches!(l.nickname.as_str(), "Device" | "power"));
        let now: Vec<_> = now.into_iter().filter(|l| l.is_project || !known.contains(&l.path)).collect();
        // Also those of another project that was open before.
        let listed: BTreeSet<_> = self.libraries.iter().filter(|l| !l.is_project).map(|l| l.path.clone()).collect();
        self.symbols.retain(|s| listed.contains(&s.source_file));
        self.add(scan(&now));
        if std::mem::replace(&mut self.reading, true) {
            return vec![];
        }
        let rest: Vec<_> = rest.into_iter().filter(|l| !known.contains(&l.path)).collect();
        self.reading = !rest.is_empty();
        rest
    }
    pub fn add(&mut self, symbols: Vec<SymbolSummary>) {
        // What is chosen stays chosen while the list grows.
        let chosen = self.selected_symbol().map(|s| s.lib_id.clone());
        self.symbols.extend(symbols);
        let again = chosen.and_then(|id| self.filtered(200).iter().position(|s| s.lib_id == id));
        self.selected_idx = again.unwrap_or(0);
        self.refresh_preview();
    }

    pub fn open(&mut self, power_only: bool) {
        self.is_open = true;
        self.power_only = power_only;
        self.change = None;
        self.query.clear();
        self.selected_idx = 0;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn close(&mut self) {
        self.is_open = false;
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected_idx = 0;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn filtered(&self, limit: usize) -> Vec<&SymbolSummary> {
        let needle = self.query.trim().to_ascii_lowercase();
        let mut scored: Vec<(u8, &SymbolSummary)> = self
            .symbols
            .iter()
            .filter(|s| !self.power_only || s.is_power)
            .filter_map(|s| {
                if needle.is_empty() {
                    return Some((2, s));
                }
                let name_l = s.name.to_ascii_lowercase();
                let lib_id_l = s.lib_id.to_ascii_lowercase();
                if name_l == needle || lib_id_l == needle {
                    Some((0, s))
                } else if name_l.starts_with(&needle) {
                    Some((1, s))
                } else if lib_id_l.contains(&needle) {
                    Some((2, s))
                } else if s.description.to_ascii_lowercase().contains(&needle)
                    || s.keywords.to_ascii_lowercase().contains(&needle)
                    || s.footprint.to_ascii_lowercase().contains(&needle)
                {
                    Some((3, s))
                } else {
                    None
                }
            })
            .collect();

        scored.sort_by(|(ra, a), (rb, b)| ra.cmp(rb).then_with(|| a.lib_id.cmp(&b.lib_id)));
        scored.into_iter().take(limit).map(|(_, s)| s).collect()
    }

    pub fn selected_symbol(&self) -> Option<&SymbolSummary> {
        let matches = self.filtered(200);
        matches.get(self.selected_idx).copied()
    }

    pub fn select_index(&mut self, idx: usize) {
        self.selected_idx = idx;
        self.selected_unit = 1;
        self.refresh_preview();
    }

    pub fn refresh_preview(&mut self) {
        let Some(sym) = self.selected_symbol().cloned() else {
            self.preview = None;
            self.preview_lib_id = None;
            return;
        };
        if self.preview_lib_id.as_deref() == Some(sym.lib_id.as_str()) && self.preview.is_some() {
            return;
        }
        self.preview = extract_preview_geometry(&sym.source_file, &sym.name, self.selected_unit).ok();
        self.preview_lib_id = Some(sym.lib_id);
    }
}

/// Actions emitted by the Symbol Browser modal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SymbolBrowserAction {
    Close,
    SetQuery(String),
    TogglePowerOnly,
    SelectIndex(usize),
    SelectUnit(u32),
    PlaceSymbol {
        lib_id: String,
        unit: u32,
        source_file: PathBuf,
    },
    QuickPower(String),
}

pub type SymbolBrowserCallback = Rc<dyn Fn(SymbolBrowserAction, &mut Window, &mut App)>;

/// Render a live vector preview of `SymbolPreviewGeometry` using GPUI `PathBuilder`.
fn render_preview_canvas(geom: Option<SymbolPreviewGeometry>, theme: &Theme) -> impl IntoElement {
    let body_color = rgb(0xe05252);
    let pin_color = rgb(0x4ec9b0);
    let bg_color = theme.canvas_bg();
    let grid_color = theme.line();

    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _cx| {
            window.with_content_mask(Some(ContentMask { bounds }), |w| {
                w.paint_quad(gpui::fill(bounds, bg_color));

                let bx = f32::from(bounds.origin.x) as f64;
                let by = f32::from(bounds.origin.y) as f64;
                let bw = f32::from(bounds.size.width) as f64;
                let bh = f32::from(bounds.size.height) as f64;

                // Subtle crosshair at center
                let mut axis = PathBuilder::stroke(px(1.0));
                axis.move_to(point(px((bx + bw * 0.5) as f32), px(by as f32)));
                axis.line_to(point(px((bx + bw * 0.5) as f32), px((by + bh) as f32)));
                axis.move_to(point(px(bx as f32), px((by + bh * 0.5) as f32)));
                axis.line_to(point(px((bx + bw) as f32), px((by + bh * 0.5) as f32)));
                if let Ok(path) = axis.build() {
                    w.paint_path(path, grid_color);
                }

                let Some(ref g) = geom else {
                    return;
                };
                let [min_x, min_y, max_x, max_y] = g.bounds;
                let span_x = (max_x - min_x).max(4.0);
                let span_y = (max_y - min_y).max(4.0);
                let pad = 20.0;
                let scale = ((bw - pad * 2.0) / span_x)
                    .min((bh - pad * 2.0) / span_y)
                    .clamp(2.0, 28.0);
                let cx_w = (min_x + max_x) * 0.5;
                let cy_w = (min_y + max_y) * 0.5;
                let to_px = |p: [f64; 2]| {
                    point(
                        px((bx + bw * 0.5 + (p[0] - cx_w) * scale) as f32),
                        px((by + bh * 0.5 + (p[1] - cy_w) * scale) as f32),
                    )
                };

                // Body lines & rects
                let mut body = PathBuilder::stroke(px(1.6));
                for &(a, b) in &g.lines {
                    body.move_to(to_px(a));
                    body.line_to(to_px(b));
                }
                for &(a, b) in &g.rects {
                    let p0 = to_px([a[0], a[1]]);
                    let p1 = to_px([b[0], a[1]]);
                    let p2 = to_px([b[0], b[1]]);
                    let p3 = to_px([a[0], b[1]]);
                    body.move_to(p0);
                    body.line_to(p1);
                    body.line_to(p2);
                    body.line_to(p3);
                    body.line_to(p0);
                }
                for &(c, r) in &g.circles {
                    let segs = 24;
                    for s in 0..=segs {
                        let ang = (s as f64) * std::f64::consts::TAU / (segs as f64);
                        let pt = to_px([c[0] + r * ang.cos(), c[1] + r * ang.sin()]);
                        if s == 0 {
                            body.move_to(pt);
                        } else {
                            body.line_to(pt);
                        }
                    }
                }
                if let Ok(path) = body.build() {
                    w.paint_path(path, body_color);
                }

                // Pins
                let mut pins = PathBuilder::stroke(px(1.5));
                for pin in &g.pins {
                    pins.move_to(to_px(pin.at));
                    pins.line_to(to_px(pin.end));
                    // Small diamond/dot at wire connection end
                    let tip = to_px(pin.at);
                    let r = px(2.5);
                    pins.move_to(point(tip.x - r, tip.y));
                    pins.line_to(point(tip.x, tip.y - r));
                    pins.line_to(point(tip.x + r, tip.y));
                    pins.line_to(point(tip.x, tip.y + r));
                    pins.line_to(point(tip.x - r, tip.y));
                }
                if let Ok(path) = pins.build() {
                    w.paint_path(path, pin_color);
                }
            });
        },
    )
    .w_full()
    .h(px(188.0))
}

/// Render the Place Symbol / Place Power modal overlay.
pub fn render_symbol_browser(
    state: &SymbolBrowserState,
    theme: &Theme,
    on_action: &SymbolBrowserCallback,
) -> impl IntoElement {
    let matches = state.filtered(80);
    let selected = state.selected_symbol();
    let cb_close = on_action.clone();
    let cb_power_toggle = on_action.clone();

    let mut list = div()
        .id("symbol-browser-list-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col();

    if matches.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_3()
                .text_size(px(11.0))
                .text_color(theme.faint())
                .child("No symbols matching query."),
        );
    } else {
        for (idx, sym) in matches.iter().enumerate() {
            let is_sel = idx == state.selected_idx;
            let cb_sel = on_action.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .px_2()
                    .py(px(4.0))
                    .cursor_pointer()
                    .bg(if is_sel { theme.active() } else { theme.panel() })
                    .border_b_1()
                    .border_color(theme.bg())
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb_sel(SymbolBrowserAction::SelectIndex(idx), window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(if is_sel { theme.text() } else { theme.dim() })
                                    .child(SharedString::from(sym.lib_id.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(theme.faint())
                                    .child(SharedString::from(format!("{} pins", sym.pin_count))),
                            ),
                    )
                    .when(!sym.description.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(9.0))
                                .text_color(theme.faint())
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(SharedString::from(sym.description.clone())),
                        )
                    }),
            );
        }
    }

    let mut quick_power_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap_1()
        .px_2()
        .py_1()
        .bg(theme.bg())
        .border_b_1()
        .border_color(theme.line());
    for &rail in QUICK_POWER_RAILS {
        let cb = on_action.clone();
        quick_power_bar = quick_power_bar.child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .bg(theme.raise())
                .border_1()
                .border_color(theme.line())
                .cursor_pointer()
                .text_size(px(10.0))
                .text_color(theme.warn())
                .hover(|s| s.bg(theme.hover()).text_color(theme.text()))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cb(SymbolBrowserAction::QuickPower(rail.to_string()), window, cx);
                })
                .child(rail),
        );
    }

    let meta_row = |k: &'static str, v: String| {
        div()
            .flex()
            .flex_row()
            .justify_between()
            .gap_2()
            .text_size(px(10.0))
            .child(div().text_color(theme.faint()).child(k))
            .child(
                div()
                    .text_color(theme.text())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(SharedString::from(if v.is_empty() { "—".to_string() } else { v })),
            )
    };

    let place_footer = if let Some(sym) = selected {
        let lib_id = sym.lib_id.clone();
        let source_file = sym.source_file.clone();
        let unit = state.selected_unit;
        let cb_place = on_action.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .pt_2()
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(theme.dim())
                    .child(SharedString::from(format!(
                        "Unit {} of {}",
                        state.selected_unit, sym.unit_count
                    ))),
            )
            .child(
                div()
                    .px_3()
                    .py_1()
                    .bg(theme.accent())
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(theme.on_accent())
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb_place(
                            SymbolBrowserAction::PlaceSymbol {
                                lib_id: lib_id.clone(),
                                unit,
                                source_file: source_file.clone(),
                            },
                            window,
                            cx,
                        );
                    })
                    .child(if state.change.is_some() { "Change (Enter)" } else { "Place Symbol (Enter)" }),
            )
    } else {
        div()
    };

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme.overlay_backdrop())
        .child(
            div()
                .w(px(760.0))
                .h(px(520.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                // Header
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap_2()
                                        .text_size(px(12.0))
                                        .text_color(theme.text())
                                        .child(
                                            icon(if state.power_only {
                                                Icon::PlacePower
                                            } else {
                                                Icon::PlaceSymbol
                                            })
                                            .size(px(15.0))
                                            .text_color(theme.accent()),
                                        )
                                        .child(match &state.change {
                                            Some(parts) => format!("Change {parts} to"),
                                            None if state.power_only => "Place Power Symbol (P)".into(),
                                            None => "Choose Symbol (A)".into(),
                                        })
                                        .when(state.reading, |d| {
                                            d.child(div().text_color(theme.faint()).child("Reading KiCad's libraries…"))
                                        }),
                                )
                                .child(
                                    div()
                                        .px_2()
                                        .py(px(2.0))
                                        .cursor_pointer()
                                        .bg(if state.power_only {
                                            theme.active()
                                        } else {
                                            theme.panel()
                                        })
                                        .border_1()
                                        .border_color(if state.power_only {
                                            theme.accent()
                                        } else {
                                            theme.line()
                                        })
                                        .text_size(px(10.0))
                                        .text_color(theme.text())
                                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                            cb_power_toggle(
                                                SymbolBrowserAction::TogglePowerOnly,
                                                window,
                                                cx,
                                            );
                                        })
                                        .child("Power Only"),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(theme.faint())
                                        .child(SharedString::from(format!(
                                            "{} libs · {} symbols",
                                            state.libraries.len(),
                                            state.symbols.len()
                                        ))),
                                ),
                        )
                        .child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(theme.dim())
                                .hover(|s| s.text_color(theme.text()))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cb_close(SymbolBrowserAction::Close, window, cx);
                                })
                                .child("Esc"),
                        ),
                )
                // Search display bar
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py(px(6.0))
                        .bg(theme.bg())
                        .border_b_1()
                        .border_color(theme.line())
                        .text_size(px(11.0))
                        .text_color(if state.query.is_empty() {
                            theme.faint()
                        } else {
                            theme.text()
                        })
                        .child(icon(Icon::Search).size(px(13.0)).text_color(theme.faint()))
                        .child(SharedString::from(if state.query.is_empty() {
                            "Type to filter by name, library, description, or footprint…".to_string()
                        } else {
                            format!("Filter: {}", state.query)
                        })),
                )
                // Quick Power chips when in power mode
                .when(state.power_only, |el| el.child(quick_power_bar))
                // Split body: list left, live vector preview + metadata right
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .w(px(340.0))
                                .h_full()
                                .flex()
                                .flex_col()
                                .border_r_1()
                                .border_color(theme.line())
                                .child(list),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h_full()
                                .flex()
                                .flex_col()
                                .justify_between()
                                .p_3()
                                .gap_2()
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .child(
                                            div()
                                                .border_1()
                                                .border_color(theme.line())
                                                .child(render_preview_canvas(
                                                    state.preview.clone(),
                                                    theme,
                                                )),
                                        )
                                        .when_some(selected, |el, sym| {
                                            el.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(meta_row("Symbol", sym.lib_id.clone()))
                                                    .child(meta_row(
                                                        "Reference",
                                                        sym.reference.clone(),
                                                    ))
                                                    .child(meta_row("Value", sym.value.clone()))
                                                    .child(meta_row(
                                                        "Footprint",
                                                        sym.footprint.clone(),
                                                    ))
                                                    .child(meta_row(
                                                        "Description",
                                                        sym.description.clone(),
                                                    ))
                                                    .child(meta_row(
                                                        "Datasheet",
                                                        sym.datasheet.clone(),
                                                    )),
                                            )
                                        }),
                                )
                                .child(place_footer),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_SYM_LIB: &str = r##"(kicad_symbol_lib (version 20241209) (generator "test")
  (symbol "R" (in_bom yes) (on_board yes)
    (property "Reference" "R" (at 2.032 0 90))
    (property "Value" "R" (at 0 0 90))
    (property "Footprint" "Resistor_SMD:R_0603" (at 0 0 0))
    (property "Description" "Resistor" (at 0 0 0))
    (symbol "R_0_1"
      (rectangle (start -1.016 -2.54) (end 1.016 2.54))
    )
    (symbol "R_1_1"
      (pin passive line (at 0 3.81 270) (length 1.27) (name "~") (number "1"))
      (pin passive line (at 0 -3.81 90) (length 1.27) (name "~") (number "2"))
    )
  )
  (symbol "R_Small" (extends "R")
    (property "Reference" "R" (at 0 0 0))
    (property "Value" "R_Small" (at 0 0 0))
    (property "Description" "Resistor, small symbol" (at 0 0 0))
  )
  (symbol "GND" (power) (in_bom yes) (on_board yes)
    (property "Reference" "#PWR" (at 0 -6.35 0))
    (property "Value" "GND" (at 0 -3.81 0))
    (symbol "GND_0_1"
      (polyline (pts (xy 0 0) (xy 0 -1.27) (xy 1.27 -1.27) (xy 0 -2.54) (xy -1.27 -1.27) (xy 0 -1.27)))
    )
    (symbol "GND_1_1"
      (pin power_in line (at 0 0 270) (length 0) (name "~") (number "1"))
    )
  )
)"##;

    #[test]
    fn fast_scanner_indexes_symbols_power_and_pins() {
        let syms = scan_library_str("Device", Path::new("Device.kicad_sym"), SAMPLE_SYM_LIB);
        assert_eq!(syms.len(), 3);
        assert_eq!(syms[0].lib_id, "Device:R");
        assert_eq!(syms[0].pin_count, 2);
        assert_eq!(syms[0].footprint, "Resistor_SMD:R_0603");
        assert!(!syms[0].is_power);

        assert_eq!(syms[2].lib_id, "Device:GND");
        assert!(syms[2].is_power);
        assert_eq!(syms[2].reference, "#PWR");
    }

    #[test]
    fn preview_geometry_resolves_extends_and_extracts_shapes() {
        let geom = extract_preview_geometry_from_str(SAMPLE_SYM_LIB, "R_Small", 1).unwrap();
        assert_eq!(geom.rects.len(), 1);
        assert_eq!(geom.pins.len(), 2);
        assert!(geom.bounds[0] < geom.bounds[2]);
        assert!(geom.bounds[1] < geom.bounds[3]);
    }

    #[test]
    fn browser_search_ranks_exact_and_filters_power() {
        let mut state = SymbolBrowserState::default();
        state.symbols = scan_library_str("Device", Path::new("Device.kicad_sym"), SAMPLE_SYM_LIB);
        state.set_query("R".into());
        let matches = state.filtered(10);
        assert_eq!(matches[0].name, "R");

        state.open(true);
        let power = state.filtered(10);
        assert_eq!(power.len(), 1);
        assert_eq!(power[0].name, "GND");
    }
}
