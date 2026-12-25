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

/// The texts known to be in KiCad's own font, plus a pure origin-relative stroke cache
/// and reusable scratch buffers so repeated labels and post-edit refreshes avoid FFI churn.
#[derive(Clone, Default)]
pub(super) struct Fonts {
    /// Of this revision: what is undone may bring other letters back.
    plain: RefCell<(u64, HashSet<u64>)>,
    strokes: RefCell<HashMap<StrokeKey, Vec<Vec<[i64; 2]>>>>,
    scratch: RefCell<(Vec<kicad_scene_StrokeRun>, Vec<kicad_scene_Pt>)>,
    /// What the texts of one item say beside what a scene has, as their file does: of the last item asked
    /// for, since its texts follow each other.
    parts: RefCell<Option<((u64, u64, u64), HashMap<(u64, u64), sexpr::Sexpr>)>>,
    /// The file just opened has no text in another font.
    pub(super) none: bool,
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

/// Whether a board's file keeps outlines for any text. If it cannot be told, it may.
pub(super) fn has_outlines(path: &Path) -> bool {
    fs::read(path).map_or(true, |b| contains_bytes(&b, b"(render_cache"))
}

impl Doc {
    /// A text as the file has it, if there is more to it than usual. One of a footprint or a table is no
    /// item to the engine, so it comes out of the whole.
    fn as_filed(&self, t: Raw) -> Option<sexpr::Sexpr> {
        const MORE: [&str; 4] = ["(render_cache", "unlocked", "(fp_text_box", "(table"];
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
        // Only a board turns the text of its parts; a schematic's is turned already.
        let turn = |own| if self.kind == KB_DOC_BOARD { Self::upright(t, own, mm(p.x2)) } else { mm(p.x2) };
        let turned = turn(None) != mm(p.x2);
        let known = self.kind == KB_DOC_BOARD && (t.uuid_hi, t.uuid_lo) != (0, 0);
        let own = if known && (turned || !plain) { self.as_filed(t) } else { None };
        let angle = turn(own.as_ref());
        let font = own.as_ref().and_then(|n| Self::outlines(n, text));
        if font.is_none() {
            let mut known = self.fonts.plain.borrow_mut();
            if known.0 != self.rev {
                *known = (self.rev, HashSet::new());
            }
            known.1.insert(key);
        }
        let outlined = font.is_some();
        let lines = font.map_or_else(|| self.strokes(p, text, angle), Ok)?;
        if lines.is_empty() {
            return Ok(vec![]);
        }
        let pen = self.pen(p);
        let letters = |lines: Vec<Vec<XY>>, cut| if outlined {
            lines.into_iter().map(|l| (Shape::Polygon(l.into(), 0.), cut)).collect()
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
        for &[x, y] in lines.iter().flatten() {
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
