//! Move Exactly, Position Relative and Create Array: what their forms ask, and the places they
//! work out. The patterns are KiCad's.
use super::*;

const POLAR: &str = "Measured";
const SHAPE: &str = "Shape";
const FROM: &str = "From";
const ABOUT: &str = "Turn about";
const OWN: &str = "its own point, each item";
const MIDDLE: &str = "the middle of the selection";
/// More than this is a slip of the finger.
const MOST: usize = 10_000;

/// What these forms know of the board.
#[derive(Default)]
pub(super) struct Ground {
    /// What is selected, parts first and by number.
    pub held: Vec<Spot>,
    /// The chosen pads, whose footprints are held, when no footprint was chosen itself.
    pub pads: Vec<Spot>,
    /// Every footprint, by number.
    pub parts: Vec<Spot>,
    pub middle: XY,
    /// The origins the board or the person has set.
    pub origins: Vec<(String, XY)>,
}
impl Ground {
    fn point(&self, name: &str) -> Option<XY> {
        let origin = self.origins.iter().find(|o| o.0 == name).map(|o| o.1);
        origin.or_else(|| self.parts.iter().find(|p| p.reference.as_deref() == Some(name)).map(|p| p.at))
    }
    /// What Position Relative goes by, as in KiCad: the leftmost footprint, or else pad, or else item.
    fn lead(&self) -> Option<&Spot> {
        let left = |a: &&Spot, b: &&Spot| a.at[0].total_cmp(&b.at[0]).then(a.at[1].total_cmp(&b.at[1]));
        if let Some(pad) = self.pads.iter().min_by(left) {
            return Some(pad);
        }
        self.held.iter().filter(|s| s.reference.is_some()).min_by(left).or_else(|| self.held.iter().min_by(left))
    }
}
/// `C2` before `C10`.
pub(super) fn by_number(spots: &mut [Spot]) {
    spots.sort_by_cached_key(|s| {
        let name = s.reference.clone().unwrap_or_default();
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned();
        (s.reference.is_none(), name[stem.len()..].parse::<u64>().unwrap_or(0), stem)
    });
    spots.sort_by_cached_key(|s| {
        let name = s.reference.clone().unwrap_or_default();
        (s.reference.is_none(), name.trim_end_matches(|c: char| c.is_ascii_digit()).to_owned())
    });
}

/// A row and column of the grid array.
#[derive(Clone, Copy, Debug)]
struct Grid {
    columns: usize,
    rows: usize,
    pitch: XY,
    /// How far each row goes to the side, and each column down.
    slant: XY,
    stagger: i64,
    stagger_rows: bool,
    /// Along the rows first.
    across: bool,
    back_and_forth: bool,
    centred: bool,
}
impl Grid {
    /// Where the `n`th goes, seen from the first or from the middle.
    fn at(&self, n: usize) -> XY {
        let long = if self.across { self.columns } else { self.rows };
        let (mut a, b) = (n % long, n / long);
        if self.back_and_forth && b % 2 == 1 {
            a = long - a - 1;
        }
        let (column, row) = if self.across { (a, b) } else { (b, a) };
        let (x, y) = (column as f64, row as f64);
        let mut p = [x * self.pitch[0] + y * self.slant[0], y * self.pitch[1] + x * self.slant[1]];
        let every = self.stagger.unsigned_abs() as usize;
        if every > 1 {
            let k = (if self.stagger_rows { row } else { column } % every) as f64 / self.stagger as f64;
            let by = if self.stagger_rows { [self.pitch[0], self.slant[1]] } else { [self.slant[0], self.pitch[1]] };
            p = [p[0] + by[0] * k, p[1] + by[1] * k];
        }
        if self.centred {
            let (c, r) = ((self.columns - 1) as f64, (self.rows - 1) as f64);
            p[0] -= (c * self.pitch[0] + r * self.slant[0]) / 2.;
            p[1] -= (r * self.pitch[1] + c * self.slant[1]) / 2.;
        }
        p
    }
}

/// A point turned counterclockwise as seen on the board, where Y goes down.
fn turned(p: XY, about: XY, degrees: f64) -> XY {
    let (s, c) = degrees.to_radians().sin_cos();
    let (x, y) = (p[0] - about[0], p[1] - about[1]);
    [about[0] + x * c + y * s, about[1] + y * c - x * s]
}
/// To the nanometre that KiCad keeps.
fn exact(p: XY) -> XY {
    p.map(|v| (v * 1e6).round() / 1e6)
}
fn point(p: XY) -> String {
    format!("{}, {}", mm(p[0]), mm(p[1]))
}

impl Form {
    pub(super) fn typed(&self, name: &str) -> Result<&str, String> {
        let text = self.fields.iter().find_map(|f| match &f.value {
            Value::Text(t) if f.name == name => Some(t.text.trim()),
            _ => None,
        });
        text.ok_or_else(|| format!("{name} is missing"))
    }
    pub(super) fn long(&self, name: &str) -> Result<f64, String> {
        crate::engine::length(self.typed(name)?).map_err(|e| format!("{name}: {e}"))
    }
    fn angle(&self, name: &str) -> Result<f64, String> {
        let text = self.typed(name)?;
        let v = text.trim_end_matches('°').trim_end().parse::<f64>().ok().filter(|v| v.abs() <= 3600.);
        v.ok_or_else(|| format!("{name}: {text} is not an angle"))
    }
    fn whole(&self, name: &str) -> Result<i64, String> {
        let text = self.typed(name)?;
        text.parse().map_err(|_| format!("{name}: {text} is not a whole number"))
    }
    fn count(&self, name: &str) -> Result<usize, String> {
        usize::try_from(self.whole(name)?).ok().filter(|n| (1..=MOST).contains(n)).ok_or_else(|| format!("{name} goes from 1 to {MOST}"))
    }
    /// The place in its list of what is chosen.
    pub(super) fn index(&self, name: &str) -> usize {
        self.fields.iter().find_map(|f| match f.value {
            Value::One(_, i) if f.name == name => Some(i),
            _ => None,
        }).unwrap_or(0)
    }
    fn word(&self, name: &str) -> &str {
        self.fields.iter().find_map(|f| match &f.value {
            Value::One(all, i) if f.name == name => Some(all[*i].as_str()),
            _ => None,
        }).unwrap_or("")
    }
    pub(super) fn text(&mut self, name: &str, value: impl Into<String>) {
        self.fields.push(Field::new(name, Value::Text(TextBox::line(value.into()))));
    }
    /// The field just added shows only while this list is at that place.
    pub(super) fn when(&mut self, name: &'static str, at: usize) {
        if let Some(f) = self.fields.last_mut() {
            f.when = Some((name, at));
        }
    }

    fn lay_out_offset(&mut self, x: &str, y: &str) {
        self.one(POLAR, "along X and Y", ["as distance and angle".into()]);
        for (name, at) in [(x, 0), (y, 0), ("Distance", 1), ("Angle (90° is down)", 1)] {
            self.text(name, "0");
            self.when(POLAR, at);
        }
    }
    fn offset(&self, x: &str, y: &str) -> Result<XY, String> {
        if self.index(POLAR) == 0 {
            return Ok([self.long(x)?, self.long(y)?]);
        }
        let (r, a) = (self.long("Distance")?, self.angle("Angle (90° is down)")?.to_radians());
        Ok(exact([r * a.cos(), r * a.sin()]))
    }
    pub(super) fn lay_out_places(&mut self) {
        let origins: Vec<String> = self.ground.origins.iter().map(|o| o.0.clone()).collect();
        match self.kind {
            Kind::Move => {
                self.head("Move");
                self.lay_out_offset("Move X", "Move Y");
                self.head("Turn");
                self.text("Turn by (degrees)", "0");
                // One item turns about its own point first, several about their middle.
                let (first, then) = if self.ground.held.len() > 1 { (MIDDLE, OWN) } else { (OWN, MIDDLE) };
                self.one(ABOUT, first, [then.to_owned()].into_iter().chain(origins));
            }
            Kind::Relative => {
                let names = self.ground.parts.iter().filter(|p| !self.selected.contains(&p.id)).filter_map(|p| p.reference.clone()).filter(|r| !r.is_empty());
                let all: Vec<String> = origins.into_iter().chain(names).collect();
                self.head("Put it");
                self.one(FROM, &all[0], all[1..].iter().cloned());
                self.lay_out_offset("Offset X", "Offset Y");
            }
            _ => {
                let ring = usize::from(self.kind == Kind::Ring);
                self.head("Array");
                self.one(SHAPE, "a grid", ["a circle".into()]);
                if let Some(Field { value: Value::One(_, at), .. }) = self.fields.last_mut() {
                    *at = ring;
                }
                for (name, value) in [
                    ("Columns", "5"), ("Rows", "5"), ("Column spacing", "2.54"), ("Row spacing", "2.54"),
                    ("Each row shifts by", "0"), ("Each column shifts by", "0"), ("Stagger every", "1"),
                ] {
                    self.text(name, value);
                    self.when(SHAPE, 0);
                }
                self.one("Stagger", "rows", ["columns".into()]);
                self.when(SHAPE, 0);
                self.one("Counted", "along the rows", ["along the columns".into()]);
                self.when(SHAPE, 0);
                self.tick("Every other line counts back", false);
                self.when(SHAPE, 0);
                self.one("The selection is", "the first of the array", ["its middle".into()]);
                self.when(SHAPE, 0);
                let middle = match &self.ground.held[..] {
                    [one] => one.at,
                    _ => self.ground.middle,
                };
                for (name, value) in [
                    ("Centre X", mm(middle[0])), ("Centre Y", mm(middle[1])), ("Count", "4".into()),
                    ("Angle between (0: all round)", "0".into()), ("First at angle", "0".into()),
                ] {
                    self.text(name, value);
                    self.when(SHAPE, 1);
                }
                self.one("Goes", "clockwise", ["counterclockwise".into()]);
                self.when(SHAPE, 1);
                self.tick("Turn the items too", true);
                self.when(SHAPE, 1);
                self.head("The selected items");
                self.one("Fill it with", "copies of them", ["themselves, by number".into()]);
                self.one("References", "the next free ones", ["the same again".into()]);
                self.when("Fill it with", 0);
            }
        }
    }

    pub(super) fn place(&self) -> Result<(Edit, String), String> {
        let held = &self.ground.held;
        match self.kind {
            Kind::Move => {
                let delta = self.offset("Move X", "Move Y")?;
                let degrees = self.angle("Turn by (degrees)")?;
                if delta == [0.; 2] && degrees % 360. == 0. {
                    return Err("Type how far to move or turn".into());
                }
                let about = match self.word(ABOUT) {
                    OWN => None,
                    // The middle has moved along.
                    MIDDLE => Some(exact([self.ground.middle[0] + delta[0], self.ground.middle[1] + delta[1]])),
                    name => self.ground.point(name),
                };
                let moves = held.iter().map(|s| (s.id, Place { delta, degrees, about })).collect();
                let mut say = vec![];
                if delta != [0.; 2] {
                    say.push(format!("by {}", point(delta)));
                }
                if degrees % 360. != 0. {
                    say.push(format!("turned {degrees}°"));
                }
                Ok((Edit::Arrange { moves, copies: vec![], renumber: false }, format!("Moves {} {}", counted(held.len(), "item"), say.join(", "))))
            }
            Kind::Relative => {
                let from = self.word(FROM);
                let base = self.ground.point(from).ok_or_else(|| format!("{from} is not there"))?;
                let by = self.offset("Offset X", "Offset Y")?;
                let lead = self.ground.lead().ok_or("Select something first")?;
                let to = exact([base[0] + by[0], base[1] + by[1]]);
                let delta = exact([to[0] - lead.at[0], to[1] - lead.at[1]]);
                let name = lead.reference.clone().unwrap_or_else(|| "The first item".into());
                if delta == [0.; 2] {
                    return Err(format!("{name} is there already"));
                }
                let moves = held.iter().map(|s| (s.id, Place { delta, ..Place::default() })).collect();
                let rest = if held.len() > 1 { format!(", and {} with it", counted(held.len() - 1, "item")) } else { String::new() };
                Ok((Edit::Arrange { moves, copies: vec![], renumber: false }, format!("{name} goes to {}{rest}", point(to))))
            }
            _ => self.array(),
        }
    }
    fn array(&self) -> Result<(Edit, String), String> {
        let held = &self.ground.held;
        // Where the nth goes from where an item is.
        let (n, place): (usize, Box<dyn Fn(usize, XY) -> Place>) = if self.index(SHAPE) == 0 {
            let grid = Grid {
                columns: self.count("Columns")?,
                rows: self.count("Rows")?,
                pitch: [self.long("Column spacing")?, self.long("Row spacing")?],
                slant: [self.long("Each row shifts by")?, self.long("Each column shifts by")?],
                stagger: self.whole("Stagger every")?,
                stagger_rows: self.index("Stagger") == 0,
                across: self.index("Counted") == 0,
                back_and_forth: self.is("Every other line counts back"),
                centred: self.index("The selection is") == 1,
            };
            let n = grid.columns.checked_mul(grid.rows).ok_or("That is too many")?;
            (n, Box::new(move |k, _| Place { delta: exact(grid.at(k)), ..Place::default() }))
        } else {
            let n = self.count("Count")?;
            let centre = [self.long("Centre X")?, self.long("Centre Y")?];
            let step = Some(self.angle("Angle between (0: all round)")?).filter(|a| *a != 0.).unwrap_or(360. / n as f64);
            let (first, sign) = (self.angle("First at angle")?, if self.index("Goes") == 0 { -1. } else { 1. });
            let turn = self.is("Turn the items too");
            (n, Box::new(move |k, at| {
                let degrees = sign * (step * k as f64 + first);
                if turn {
                    return Place { delta: [0.; 2], degrees, about: Some(centre) };
                }
                let to = turned(at, centre, degrees);
                Place { delta: exact([to[0] - at[0], to[1] - at[1]]), ..Place::default() }
            }))
        };
        if n * held.len() > MOST {
            return Err(format!("That is more than {MOST} items"));
        }
        if n < 2 {
            return Err("An array has at least two places".into());
        }
        let stays = |p: &Place| p.delta == [0.; 2] && p.degrees % 360. == 0.;
        if self.index("Fill it with") == 1 {
            // Each goes from the first one's place.
            let first = held.first().ok_or("Select something first")?.at;
            let moves: Vec<(u64, Place)> = held.iter().take(n).enumerate().filter_map(|(k, s)| {
                let mut p = place(k, first);
                let to_first = [first[0] - s.at[0], first[1] - s.at[1]];
                p.delta = exact([p.delta[0] + to_first[0], p.delta[1] + to_first[1]]);
                (!stays(&p)).then_some((s.id, p))
            }).collect();
            if moves.is_empty() {
                return Err("They are like that already".into());
            }
            let left = held.len().saturating_sub(n);
            let left = if left > 0 { format!(". {} without a place", counted(left, "item")) } else { String::new() };
            let say = format!("Puts {} in place{left}", counted(held.len().min(n), "item"));
            return Ok((Edit::Arrange { moves, copies: vec![], renumber: false }, say));
        }
        // Promote footprint child pieces (texts, fields, pads) to their parent footprint before
        // computing array transforms, matching KiCad's ARRAY_TOOL::CreateArray (array_tool.cpp:253-270).
        let mut targets: Vec<(u64, XY)> = Vec::with_capacity(held.len());
        for s in held {
            let (id, at) = s.owner.unwrap_or((s.id, s.at));
            if !targets.iter().any(|&(existing, _)| existing == id) {
                targets.push((id, at));
            }
        }
        let (mut moves, mut copies) = (vec![], vec![]);
        for k in 0..n {
            for &(id, at) in &targets {
                let p = place(k, at);
                // The first place is for what is there, which the schematic knows.
                if k > 0 {
                    copies.push((id, p));
                } else if !stays(&p) {
                    moves.push((id, p));
                }
            }
        }
        let what = if targets.len() == 1 { String::new() } else { format!(" of {} items", targets.len()) };
        let say = format!("Adds {}{what}", if n == 2 { "1 copy".into() } else { format!("{} copies", n - 1) });
        Ok((Edit::Arrange { moves, copies, renumber: self.index("References") == 0 }, say))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::{Edit, Form, Grid, Ground, Kind, Place, Spot, XY, by_number, turned};

    fn form(kind: Kind) -> Form {
        let spot = |id, x, y, r: &str| Spot { id, at: [x, y], reference: (!r.is_empty()).then(|| r.into()), owner: None };
        let mut f = blank(kind);
        let mut held = vec![spot(3, 5., 5., ""), spot(1, 20., 10., "R10"), spot(2, 10., 10., "R2")];
        by_number(&mut held);
        assert_eq!(held.iter().map(|s| s.id).collect::<Vec<_>>(), [2, 1, 3]);
        f.selected = [1, 2, 3].into();
        let parts = vec![spot(9, 50., 40., "U1"), spot(1, 20., 10., "R10")];
        f.ground = Ground { held, pads: vec![], parts, middle: [15., 10.], origins: vec![("the page's corner".into(), [0.; 2]), ("the drill origin".into(), [100., 50.])] };
        f.lay_out(&[]);
        f
    }
    fn parts(f: &Form) -> (Vec<(u64, Place)>, Vec<(u64, Place)>, bool) {
        let Edit::Arrange { moves, copies, renumber } = f.edit().unwrap().0 else { panic!() };
        (moves, copies, renumber)
    }
    fn deltas(f: &Form) -> Vec<XY> {
        parts(f).0.iter().map(|m| m.1.delta).collect()
    }

    #[test]
    fn moves_are_exact() {
        let mut f = form(Kind::Move);
        assert!(f.edit().is_err());
        set(&mut f, "Move X", "100 mil");
        set(&mut f, "Move Y", "-1");
        assert_eq!(deltas(&f), [[2.54, -1.]; 3]);
        set(&mut f, "Turn by (degrees)", "30°");
        assert_eq!(parts(&f).0[0].1, Place { delta: [2.54, -1.], degrees: 30., about: Some([17.54, 9.]) });
        set(&mut f, "Turn about", "the drill origin");
        assert_eq!(parts(&f).0[0].1.about, Some([100., 50.]));
        set(&mut f, "Turn about", "its own point, each item");
        assert_eq!(parts(&f).0[0].1.about, None);
        set(&mut f, "Turn by (degrees)", "0");
        set(&mut f, "Measured", "as distance and angle");
        set(&mut f, "Distance", "2");
        set(&mut f, "Angle (90° is down)", "90");
        assert_eq!(deltas(&f)[0], [0., 2.]);
        set(&mut f, "Distance", "far");
        assert_eq!(f.edit().unwrap_err(), "Distance: far is not a length");
    }
    #[test]
    fn the_leftmost_part_goes_by_the_offset() {
        let mut f = form(Kind::Relative);
        // Never relative to what moves.
        assert!(!f.fields.iter().any(|x| format!("{x:?}").contains("R10")));
        set(&mut f, "From", "U1");
        set(&mut f, "Offset X", "-5");
        let (_, say) = f.edit().unwrap();
        assert_eq!(say, "R2 goes to 45 mm, 40 mm, and 2 items with it");
        assert_eq!(deltas(&f), [[35., 30.]; 3]);
        // Without a chosen footprint a chosen pad leads, and its footprint goes along.
        f.ground.pads = vec![Spot { id: 77, at: [22., 11.], reference: Some("Pad 1 of R10".into()), owner: None }, Spot { id: 78, at: [21., 12.], reference: Some("Pad 2 of R10".into()), owner: None }];
        assert_eq!(f.ground.lead().unwrap().id, 78);
        let (moves, _, _) = parts(&f);
        assert!(moves.iter().all(|m| ![77, 78].contains(&m.0)));
    }
    #[test]
    fn a_grid_is_counted_as_kicad_does() {
        let g = Grid { columns: 3, rows: 2, pitch: [2., 1.], slant: [0.; 2], stagger: 1, stagger_rows: true, across: true, back_and_forth: false, centred: false };
        let all = |g: Grid| (0..g.columns * g.rows).map(|n| g.at(n)).collect::<Vec<_>>();
        assert_eq!(all(g), [[0., 0.], [2., 0.], [4., 0.], [0., 1.], [2., 1.], [4., 1.]]);
        assert_eq!(all(Grid { back_and_forth: true, ..g })[3..], [[4., 1.], [2., 1.], [0., 1.]]);
        assert_eq!(all(Grid { across: false, ..g })[..3], [[0., 0.], [0., 1.], [2., 0.]]);
        assert_eq!(all(Grid { slant: [0.5, 0.25], ..g })[3..5], [[0.5, 1.], [2.5, 1.25]]);
        assert_eq!(all(Grid { stagger: 2, ..g })[3], [1., 1.]);
        assert_eq!(all(Grid { stagger: -2, ..g })[3], [-1., 1.]);
        assert_eq!(all(Grid { centred: true, ..g })[0], [-2., -0.5]);
    }
    #[test]
    fn an_array_keeps_what_is_there() {
        let mut f = form(Kind::Array);
        assert_eq!(f.edit().unwrap().1, "Adds 24 copies of 3 items");
        set(&mut f, "Columns", "2");
        set(&mut f, "Rows", "1");
        let (moves, copies, renumber) = parts(&f);
        assert!(moves.is_empty() && renumber);
        assert_eq!(copies.iter().map(|c| (c.0, c.1.delta)).collect::<Vec<_>>(), [(2, [2.54, 0.]), (1, [2.54, 0.]), (3, [2.54, 0.])]);
        set(&mut f, "The selection is", "its middle");
        assert_eq!((parts(&f).0.len(), parts(&f).0[0].1.delta), (3, [-1.27, 0.]));
        set(&mut f, "Rows", "0");
        assert!(f.edit().is_err());
        set(&mut f, "Rows", "9000");
        assert!(f.edit().unwrap_err().contains("10000"));
    }
    #[test]
    fn a_ring_goes_round() {
        let mut f = form(Kind::Ring);
        set(&mut f, "Centre X", "10");
        set(&mut f, "Centre Y", "20");
        let (moves, copies, _) = parts(&f);
        assert!(moves.is_empty());
        assert_eq!((copies.len(), copies[0].1), (9, Place { delta: [0.; 2], degrees: -90., about: Some([10., 20.]) }));
        set(&mut f, "Turn the items too", "no");
        // From above the centre, clockwise is to the right first.
        assert_eq!(parts(&f).1[0].1, Place { delta: [10., 10.], degrees: 0., about: None });
        set(&mut f, "Fill it with", "themselves, by number");
        let (moves, copies, _) = parts(&f);
        assert!(copies.is_empty());
        // R2 stays, R10 goes to the right of the centre, the drawing below it.
        assert_eq!(moves.iter().map(|m| (m.0, m.1.delta)).collect::<Vec<_>>(), [(1, [0., 10.]), (3, [5., 25.])]);
        assert_eq!(turned([1., 0.], [0.; 2], 90.).map(|v| v.round()), [0., -1.]);
    }

    #[test]
    fn circular_copy_array_uses_parent_footprint_origin_for_child_pieces() {
        let parent = Spot { id: 10, at: [10., 0.], reference: Some("R1".into()), owner: None };
        let pad = Spot { id: (1 << 51) | (1 << 49) | 1, at: [12., 0.], reference: None, owner: Some((10, [10., 0.])) };
        let run = |held: Vec<Spot>| {
            let mut f = blank(Kind::Ring);
            f.selected = held.iter().map(|s| s.id).collect();
            f.ground = Ground { held, pads: vec![], parts: vec![parent.clone()], middle: [10., 0.], origins: vec![] };
            f.lay_out(&[]);
            set(&mut f, "Count", "2");
            set(&mut f, "Centre X", "0");
            set(&mut f, "Centre Y", "0");
            set(&mut f, "Turn the items too", "no");
            let (edit, say) = f.edit().unwrap();
            let Edit::Arrange { moves, copies, .. } = edit else { panic!() };
            (moves, copies, say)
        };
        let (m_parent, c_parent, say_parent) = run(vec![parent.clone()]);
        let (m_pad, c_pad, say_pad) = run(vec![pad.clone()]);
        let (m_both, c_both, say_both) = run(vec![pad, parent.clone()]);
        // All three produce the exact same parent footprint copy at (-10, 0) (delta = [-20, 0]).
        assert!(m_parent.is_empty() && m_pad.is_empty() && m_both.is_empty());
        assert_eq!(c_parent, vec![(10, Place { delta: [-20., 0.], degrees: 0., about: None })]);
        assert_eq!(c_pad, c_parent);
        assert_eq!(c_both, c_parent);
        assert_eq!(say_pad, "Adds 1 copy");
        assert_eq!(say_both, say_parent);
    }
}
