//! Text in KiCad's own letters: their width, pen, mirroring and cut-out plates, and
//! upright on a part however it is turned.
use super::*;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

/// The texts known to be in KiCad's own font, so that reading them again is not needed.
#[derive(Clone, Default)]
pub(super) struct Fonts {
    plain: std::cell::RefCell<HashSet<u64>>,
    /// The file just opened has no text in another font.
    pub(super) none: bool,
}

/// Whether a board's file keeps outlines for any text. If it cannot be told, it may.
pub(super) fn has_outlines(path: &Path) -> bool {
    fs::read(path).map_or(true, |b| String::from_utf8_lossy(&b).contains("(render_cache"))
}

impl Doc {
    /// A part's text is turned by half when it would stand on its head, unless it says `unlocked`.
    fn upright(t: Raw, own: Option<&sexpr::Sexpr>, angle: f64) -> f64 {
        let mut turned = angle.rem_euclid(360.);
        if turned > 180. {
            turned -= 360.;
        }
        if t.parent == KB_NONE || (turned > -90. && turned <= 90.) || own.is_some_and(|n| n.flag("unlocked")) {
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
    fn strokes(&self, p: &kicad_scene_Prim, text: &str, angle: f64) -> R<Vec<Vec<XY>>> {
        if p.x1 <= 0 || p.y1 <= 0 || text.is_empty() {
            return Ok(vec![]);
        }
        let style = kicad_ffi_TextStyle {
            width: p.x1, height: p.y1, thick: units(self.pen(p))?, angle: units(angle)?, spacing: p.y2, flags: p.flags, reserved: 0,
        };
        let (mut runs, mut points) = (vec![], vec![]);
        // Few texts need more than one try.
        let (mut run_count, mut point_count) = (text.len() as u64 * 6 + 8, text.len() as u64 * 40 + 8);
        for _ in 0..2 {
            runs.resize(run_count as usize, kicad_scene_StrokeRun::default());
            points.resize(point_count as usize, kicad_scene_Pt::default());
            let code = unsafe {
                api().kb_text_strokes(
                    text.as_ptr(), text.len(), p.x0, p.y0, &style, runs.as_mut_ptr(), runs.len(), points.as_mut_ptr(), points.len(),
                    &mut run_count, &mut point_count,
                )
            };
            if code != KB_E_SMALL {
                status("text", code)?;
                break;
            }
        }
        runs.truncate(run_count as usize);
        points.truncate(point_count as usize);
        runs.iter().map(|r| Ok(slice(&points, r.first, r.count)?.iter().map(|q| xy(q.x, q.y)).collect())).collect::<R<Vec<Vec<XY>>>>()
    }

    /// The shapes of one text. The second of each says that it is cut out of the one before.
    pub(super) fn lettering(&self, p: &kicad_scene_Prim, text: &str) -> R<Vec<(Shape, bool)>> {
        let t = self.items[p.item as usize];
        let mut key = DefaultHasher::new();
        (t.uuid_hi, t.uuid_lo, text, p.x1, p.y1, p.width, p.flags).hash(&mut key);
        let key = key.finish();
        let plain = self.fonts.none || self.fonts.plain.borrow().contains(&key);
        // Only a board turns the text of its parts; a schematic's is turned already.
        let turn = |own| if self.kind == KB_DOC_BOARD { Self::upright(t, own, mm(p.x2)) } else { mm(p.x2) };
        let turned = turn(None) != mm(p.x2);
        let known = self.kind == KB_DOC_BOARD && (t.uuid_hi, t.uuid_lo) != (0, 0);
        let own = if known && (turned || !plain) { self.expression(t).ok() } else { None };
        let angle = turn(own.as_ref());
        let font = own.as_ref().and_then(|n| Self::outlines(n, text));
        if font.is_none() {
            self.fonts.plain.borrow_mut().insert(key);
        }
        let outlined = font.is_some();
        let lines = font.map_or_else(|| self.strokes(p, text, angle), Ok)?;
        if lines.is_empty() {
            return Ok(vec![]);
        }
        let pen = self.pen(p);
        let letters = |lines: Vec<Vec<XY>>, cut| if outlined {
            lines.into_iter().map(|l| (Shape::Polygon(l, 0.), cut)).collect()
        } else {
            vec![(Shape::Strokes(lines, pen, mm(p.y1), text.to_owned()), cut)]
        };
        if p.flags & KB_FLAG_KNOCKOUT == 0 || lines.is_empty() {
            return Ok(letters(lines, false));
        }
        // The plate runs along the text, with KiCad's margin around it.
        let margin = if outlined { 0. } else { pen * 0.5 } + pen.max(mm(p.y1) / 9.);
        let (s, c) = angle.to_radians().sin_cos();
        let mut area = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for &[x, y] in lines.iter().flatten() {
            let [u, v] = [x * c - y * s, x * s + y * c];
            area = [area[0].min(u), area[1].min(v), area[2].max(u), area[3].max(v)];
        }
        let [l, t, r, b] = [area[0] - margin, area[1] - margin, area[2] + margin, area[3] + margin];
        let plate = [[l, t], [r, t], [r, b], [l, b]].map(|[u, v]| [u * c + v * s, v * c - u * s]);
        let mut shapes = vec![(Shape::Polygon(plate.to_vec(), 0.), false)];
        shapes.extend(letters(lines, true));
        Ok(shapes)
    }
}

#[cfg(test)]
#[path = "board_text_tests.rs"]
mod tests;
