//! Text in KiCad's own letters: their width, pen, mirroring and cut-out plates, and
//! upright on a part however it is turned.
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

const MAX_STROKE_CACHE: usize = 32_768;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct StrokeKey {
    text: String,
    width: i64,
    height: i64,
    thick: i64,
    angle: i64,
    spacing: i64,
    flags: u32,
}

/// A text in a font of the computer, about its own anchor.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Asked {
    text: String,
    face: String,
    width: i64,
    height: i64,
    angle: i64,
    spacing: i64,
    flags: u32,
    /// Of the fonts that the file brings along: other ones may give the same name other letters.
    brought: u64,
}
/// What the engine makes of one, in nanometres.
#[derive(Clone, Default, serde::Deserialize)]
struct Drawn {
    ok: bool,
    rings: Vec<Vec<i64>>,
    /// Bars over letters, drawn with the pen of the text.
    bars: Vec<Vec<i64>>,
    /// How high its first line is.
    line: i64,
}
/// So many are kept; more only if one drawing needs them all.
const MAX_DRAWN: usize = 4096;

/// The texts known to be in KiCad's own font, plus a pure origin-relative stroke cache
/// and reusable scratch buffers so repeated labels and post-edit refreshes avoid FFI churn.
#[derive(Clone, Default)]
pub(super) struct Fonts {
    /// Of this revision: what is undone may bring other letters back.
    plain: RefCell<(u64, HashSet<u64>)>,
    strokes: RefCell<HashMap<StrokeKey, Vec<Vec<[i64; 2]>>>>,
    scratch: RefCell<(Vec<kicad_scene_StrokeRun>, Vec<kicad_scene_Pt>)>,
    /// Texts in fonts of the computer that KiCad saved no letters for, and those met that are not among them.
    /// Each with the drawing it was last used in.
    drawn: RefCell<HashMap<Asked, (std::sync::Arc<Drawn>, u64)>>,
    drawing: u64,
    wanted: RefCell<HashSet<Asked>>,
    /// What a board brings along.
    brought: (u64, std::sync::Arc<str>),
    /// What the texts of one item say beside what a scene has, as their file does: of the last item asked
    /// for, since its texts follow each other.
    parts: RefCell<Option<((u64, u64, u64), HashMap<(u64, u64), sexpr::Sexpr>)>>,
    /// The file just opened has no text in another font.
    pub(super) none: bool,
}

impl Fonts {
    /// Of a board that is being opened: whether any text is in a font of the computer (if it cannot be told,
    /// one may be), and the fonts the board brings along, which the engine has no section for.
    pub(super) fn of_board(path: &Path) -> Self {
        let Ok(file) = fs::read(path) else { return Self::default() };
        let none = !contains_bytes(&file, b"(face ");
        // Also if no text has one yet: the next that is changed may.
        let held = contains_bytes(&file, b"(type font)");
        let tree = held.then(|| sexpr::parse(&String::from_utf8_lossy(&file)).ok()).flatten();
        Self { none, brought: marked(tree.as_ref().and_then(brought).unwrap_or_default()), ..Default::default() }
    }
    /// A drawing is done: if too much is kept, all goes that it did not use.
    fn tidy(&mut self, most: usize) {
        let now = self.drawing;
        let drawn = self.drawn.get_mut();
        if drawn.len() > most {
            drawn.retain(|_, d| d.1 == now);
        }
        self.drawing += 1;
    }
}

fn contains_bytes(mut haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else {
        return true;
    };
    while let Some(pos) = haystack.iter().position(|&b| b == first) {
        haystack = &haystack[pos..];
        if haystack.starts_with(needle) {
            return true;
        }
        haystack = &haystack[1..];
    }
    false
}


/// The files that a document or part carries, if fonts are among them.
pub(super) fn brought(n: &sexpr::Sexpr) -> Option<String> {
    let files = n.get("embedded_files")?;
    files.all("file").any(|f| f.get("type").is_some_and(|t| t.arg(0) == "font")).then(|| files.compact())
}
pub(super) fn marked(files: String) -> (u64, std::sync::Arc<str>) {
    let mut mark = DefaultHasher::new();
    files.hash(&mut mark);
    (mark.finish(), files.into())
}

/// KiCad's two directions for a free text on a sheet.
fn sheet_angle(angle: f64) -> f64 {
    let a = angle.rem_euclid(360.);
    if a <= 45. || a >= 315. || (a > 135. && a <= 225.) { 0. } else { 90. }
}

impl Doc {
    /// A text as the file has it, if there is more to it than usual. One of a footprint or a table is no
    /// item to the engine, so it comes out of the whole.
    fn as_filed(&self, t: Raw) -> Option<sexpr::Sexpr> {
        const MORE: [&str; 5] = ["(render_cache", "(face ", "unlocked", "(fp_text_box", "(table"];
        let mut top = t;
        while let Some(up) = self.items.get(top.parent as usize).filter(|_| top.parent != KB_NONE) {
            top = *up;
        }
        if t.parent == KB_NONE {
            return self.expression(t).ok();
        }
        let key = (self.rev, top.uuid_hi, top.uuid_lo);
        let mut last = self.fonts.parts.borrow_mut();
        if last.as_ref().is_none_or(|l| l.0 != key) {
            let source = self.source(top).ok()?;
            let mut found = HashMap::new();
            if MORE.iter().any(|m| source.contains(m)) {
                Self::texts_in(&sexpr::parse(&source).ok()?, &mut found);
            }
            *last = Some((key, found));
        }
        last.as_ref()?.1.get(&(t.uuid_hi, t.uuid_lo)).cloned()
    }
    fn texts_in(n: &sexpr::Sexpr, found: &mut HashMap<(u64, u64), sexpr::Sexpr>) {
        for c in n.items() {
            match c.key() {
                "fp_text" | "property" | "fp_text_box" | "table_cell" => {
                    found.extend(board_edits::identity(c).and_then(|u| uuid_words(&u.arg(0))).map(|id| (id, c.clone())));
                }
                "table" | "cells" => Self::texts_in(c, found),
                _ => {}
            }
        }
    }

    /// A part's text is turned by half when it would stand on its head, unless it says `unlocked`. Boxes and
    /// tables turn as they are.
    fn upright(t: Raw, own: Option<&sexpr::Sexpr>, angle: f64) -> f64 {
        let mut turned = angle.rem_euclid(360.);
        if turned > 180. {
            turned -= 360.;
        }
        if t.parent == KB_NONE || (turned > -90. && turned <= 90.) || own.is_some_and(|n| matches!(n.key(), "fp_text_box" | "table_cell") || crate::editors::text_style::is_free(n)) {
            return angle;
        }
        if turned > 90. { turned - 180. } else { turned + 180. }
    }

    /// The outlines that KiCad saved for a text in a font of the computer, if they are of these words.
    fn outlines(own: &sexpr::Sexpr, text: &str) -> Option<Vec<Vec<XY>>> {
        let saved = own.get("render_cache")?;
        if saved.arg(0) != text {
            return None;
        }
        let ring = |p: &sexpr::Sexpr| -> Option<Vec<XY>> {
            p.get("pts")?.items()[1..].iter().map(|q| if q.key() == "xy" { Some([q.num(0)?, q.num(1)?]) } else { None }).collect()
        };
        saved.all("polygon").map(ring).collect::<Option<Vec<_>>>().filter(|r| !r.is_empty())
    }

    /// The font of the computer that an item or a field of a file names.
    pub(super) fn face(n: &sexpr::Sexpr) -> Option<String> {
        n.at(&["effects", "font", "face"]).map(|f| f.arg(0)).filter(|f| !f.is_empty() && f != "KiCad Font")
    }
    /// A text laid out in such a font, by the engine as KiCad does it. One that was not asked for yet is noted, to be
    /// asked for with the others: looking for fonts takes long, and once is enough for all.
    fn laid_out(&self, p: &kicad_scene_Prim, face: String, text: &str, angle: f64) -> R<Option<std::sync::Arc<Drawn>>> {
        let key = Asked { text: text.to_owned(), face, width: p.x1, height: p.y1, angle: units(angle)?, spacing: p.y2, flags: p.flags, brought: self.fonts_brought().0 };
        let found = self.fonts.drawn.borrow_mut().get_mut(&key).map(|d| {
            d.1 = self.fonts.drawing;
            d.0.clone()
        });
        if found.is_none() {
            self.fonts.wanted.borrow_mut().insert(key);
        }
        Ok(found.filter(|d| d.ok))
    }
    /// The fonts that the document itself brings along, with a mark that tells them from others. Not those of
    /// its footprints or library symbols: KiCad draws a text without them.
    fn fonts_brought(&self) -> (u64, std::sync::Arc<str>) {
        if self.kind == KB_DOC_SCHEMATIC {
            return self.looks.files.clone();
        }
        self.fonts.brought.clone()
    }
    /// Asks for all the texts that were noted. True if there were any. Nothing is dropped before a drawing
    /// has all it needs, or two that do not fit together would ask for each other's letters without end.
    pub(super) fn lay_out_wanted(&mut self) -> R<bool> {
        let wanted: Vec<Asked> = self.fonts.wanted.take().into_iter().collect();
        if wanted.is_empty() {
            self.fonts.tidy(MAX_DRAWN);
            return Ok(false);
        }
        let side = |a: &Asked, low, high| if a.flags & low != 0 { -1 } else { (a.flags & high != 0) as i64 };
        let texts: Vec<Value> = wanted.iter().map(|a| serde_json::json!({
            "text": a.text, "face": a.face, "w": a.width, "h": a.height, "angle": mm(a.angle),
            "hjust": side(a, KB_FLAG_LEFT, KB_FLAG_RIGHT), "vjust": side(a, KB_FLAG_TOP, KB_FLAG_BOTTOM),
            "bold": a.flags & KB_FLAG_BOLD != 0, "italic": a.flags & KB_FLAG_ITALIC != 0, "mirror": a.flags & KB_FLAG_MIRROR != 0,
            "spacing": if a.spacing > 0 { mm(a.spacing) } else { 1. },
        })).collect();
        let files = self.fonts_brought().1;
        #[derive(serde::Deserialize)]
        struct Reply { texts: Vec<Drawn> }
        // An engine that does not know them, or cannot: the letters stay those of KiCad's own font.
        let reply = dispatch("TextOutlines", &serde_json::json!({ "texts": texts, "files": &*files })).ok().and_then(|v| serde_json::from_value::<Reply>(v).ok());
        let mut found = reply.map(|r| r.texts).unwrap_or_default().into_iter();
        let mut drawn = self.fonts.drawn.borrow_mut();
        drawn.extend(wanted.into_iter().map(|a| (a, (std::sync::Arc::new(found.next().unwrap_or_default()), self.fonts.drawing))));
        Ok(true)
    }

    /// The pen for a text. The engine gives an eighth of the letters where a file names none, as on
    /// a board; a schematic then has the usual line.
    fn pen(&self, p: &kicad_scene_Prim) -> f64 {
        let named = self.kind != KB_DOC_SCHEMATIC || p.width != p.x1 / 8;
        if named { mm(p.width).max(0.001) } else { 0.1524_f64.min(mm(p.x1.min(p.y1)) * 0.25) }
    }

    /// The lines that a round pen draws for a text in KiCad's own font.
    /// `kb_text_strokes` is purely translation-invariant in `(x0, y0)`, so origin-relative
    /// nanometre polylines are cached by `(text, style)` and translated with exact integer math.
    fn strokes(&self, p: &kicad_scene_Prim, text: &str, angle: f64) -> R<Vec<Vec<XY>>> {
        if p.x1 <= 0 || p.y1 <= 0 || text.is_empty() {
            return Ok(vec![]);
        }
        let thick = units(self.pen(p))?;
        let angle_u = units(angle)?;
        let key = StrokeKey {
            text: text.to_owned(),
            width: p.x1,
            height: p.y1,
            thick,
            angle: angle_u,
            spacing: p.y2,
            flags: p.flags,
        };
        if let Some(cached) = self.fonts.strokes.borrow().get(&key) {
            return Ok(cached
                .iter()
                .map(|run| run.iter().map(|&[x, y]| xy(x + p.x0, y + p.y0)).collect())
                .collect());
        }
        let style = kicad_ffi_TextStyle {
            width: p.x1,
            height: p.y1,
            thick,
            angle: angle_u,
            spacing: p.y2,
            flags: p.flags,
            reserved: 0,
        };
        let mut scratch = self.fonts.scratch.borrow_mut();
        let (runs, points) = &mut *scratch;
        // Few texts need more than one try.
        let (mut run_count, mut point_count) = (text.len() as u64 * 6 + 8, text.len() as u64 * 40 + 8);
        for _ in 0..2 {
            if runs.len() < run_count as usize {
                runs.resize(run_count as usize, kicad_scene_StrokeRun::default());
            }
            if points.len() < point_count as usize {
                points.resize(point_count as usize, kicad_scene_Pt::default());
            }
            let code = unsafe {
                api().kb_text_strokes(
                    text.as_ptr(),
                    text.len(),
                    0,
                    0,
                    &style,
                    runs.as_mut_ptr(),
                    runs.len(),
                    points.as_mut_ptr(),
                    points.len(),
                    &mut run_count,
                    &mut point_count,
                )
            };
            if code != KB_E_SMALL {
                status("text", code)?;
                break;
            }
        }
        let local = runs[..run_count as usize]
            .iter()
            .map(|r| {
                Ok(slice(&points[..point_count as usize], r.first, r.count)?
                    .iter()
                    .map(|q| [q.x, q.y])
                    .collect::<Vec<[i64; 2]>>())
            })
            .collect::<R<Vec<Vec<[i64; 2]>>>>()?;
        let out = local
            .iter()
            .map(|run| run.iter().map(|&[x, y]| xy(x + p.x0, y + p.y0)).collect())
            .collect();
        let mut cache = self.fonts.strokes.borrow_mut();
        if cache.len() >= MAX_STROKE_CACHE {
            cache.clear();
        }
        cache.insert(key, local);
        Ok(out)
    }

    /// The shapes of one text. The second of each says that it is cut out of the one before.
    pub(super) fn lettering(&self, p: &kicad_scene_Prim, text: &str) -> R<Vec<(Shape, bool)>> {
        let t = self.items[p.item as usize];
        let mut key = DefaultHasher::new();
        (t.uuid_hi, t.uuid_lo, text, p.x1, p.y1, p.width, p.flags).hash(&mut key);
        let key = key.finish();
        let plain = self.fonts.none || {
            let known = self.fonts.plain.borrow();
            known.0 == self.rev && known.1.contains(&key)
        };
        // A board turns the text of its parts. On a sheet KiCad reads the angle of a free text as level or
        // as upwards, whatever the file has.
        let turn = |own| if self.kind == KB_DOC_BOARD {
            Self::upright(t, own, mm(p.x2))
        } else if self.kind == KB_DOC_SCHEMATIC && self.is_raised(t) {
            sheet_angle(mm(p.x2))
        } else {
            mm(p.x2)
        };
        let turned = turn(None) != mm(p.x2);
        let sheet = self.kind == KB_DOC_SCHEMATIC;
        let known = self.kind == KB_DOC_BOARD && (t.uuid_hi, t.uuid_lo) != (0, 0);
        let own = if known && (turned || !plain) { self.as_filed(t) } else { None };
        let angle = turn(own.as_ref());
        let mut font = own.as_ref().and_then(|n| Self::outlines(n, text));
        let mut bars = vec![];
        let face = if sheet { self.sheet_face(t) } else { own.as_ref().and_then(Self::face) };
        let named = face.is_some();
        if let Some(face) = face.filter(|_| font.is_none() && !text.is_empty() && p.x1 > 0 && p.y1 > 0)
            && let Some(laid) = self.laid_out(p, face, text, angle)?
        {
            // KiCad sets a free text on a sheet to where a field would have it.
            let up = if sheet && self.is_raised(t) { ((laid.line - p.y1) as f64 * 0.4).round() } else { 0. };
            let (s, c) = angle.to_radians().sin_cos();
            let by = [p.x0 - (up * s).round() as i64, p.y0 - (up * c).round() as i64];
            let lines = |all: &[Vec<i64>]| all.iter().map(|l| l.chunks_exact(2).map(|q| xy(q[0] + by[0], q[1] + by[1])).collect()).collect::<Vec<Vec<XY>>>();
            (font, bars) = (Some(lines(&laid.rings)), lines(&laid.bars));
        }
        if !named && font.is_none() && !sheet {
            let mut known = self.fonts.plain.borrow_mut();
            if known.0 != self.rev {
                *known = (self.rev, HashSet::new());
            }
            known.1.insert(key);
        }
        let outlined = font.is_some();
        let lines = font.map_or_else(|| self.strokes(p, text, angle), Ok)?;
        if lines.is_empty() && bars.is_empty() {
            return Ok(vec![]);
        }
        let pen = self.pen(p);
        let letters = |lines: Vec<Vec<XY>>, cut| if outlined {
            let over = (!bars.is_empty()).then(|| (Shape::Strokes(bars.clone().into(), pen, mm(p.y1), String::new()), cut));
            lines.into_iter().map(|l| (Shape::Polygon(l.into(), 0.), cut)).chain(over).collect()
        } else {
            vec![(Shape::Strokes(lines.into(), pen, mm(p.y1), text.to_owned()), cut)]
        };
        if p.flags & KB_FLAG_KNOCKOUT == 0 || lines.is_empty() {
            return Ok(letters(lines, false));
        }
        // The plate runs along the text, with KiCad's margin around it.
        let margin = if outlined { 0. } else { pen * 0.5 } + (pen * 0.5).max(mm(p.y1) / 9.);
        let (s, c) = angle.to_radians().sin_cos();
        let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for &[x, y] in lines.iter().chain(&bars).flatten() {
            let [u, v] = [x * c - y * s, x * s + y * c];
            area = [area[0].min(u), area[1].min(v), area[2].max(u), area[3].max(v)];
        }
        let [l, t, r, b] = [area[0] - margin, area[1] - margin, area[2] + margin, area[3] + margin];
        let plate = [[l, t], [r, t], [r, b], [l, b]].map(|[u, v]| [u * c + v * s, v * c - u * s]);
        let mut shapes = vec![(Shape::Polygon(plate.into(), 0.), false)];
        shapes.extend(letters(lines, true));
        Ok(shapes)
    }
}

#[cfg(test)]
#[path = "board_text_tests.rs"]
mod tests;
