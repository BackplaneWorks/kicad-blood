//! Turning a selection to any angle with the pointer or by typing it, and the steps that `R` makes.
//! After KiCad 17.4's `INTERACTIVE_ROTATION`: only the angle changes until it is done, all about one point.
use super::{library::spin, tools::Mirror};
use crate::canvas::{Shape, XY};

/// From above -180 up to 180.
pub fn half(a: f64) -> f64 {
    let a = a.rem_euclid(360.);
    if a > 180. { a - 360. } else { a }
}
/// Counterclockwise as seen on the board, whose Y goes down.
pub fn direction(from: XY, to: XY) -> f64 {
    if from == to { 0. } else { (from[1] - to[1]).atan2(to[0] - from[0]).to_degrees() }
}
/// How far to turn what stands at `angle` to get it to the next multiple of `step`.
pub fn to_next(angle: f64, step: f64) -> f64 {
    if step == 0. {
        return 0.;
    }
    // In units of the signed step both ways go up. An angle is kept to a millionth of a degree.
    let mut index = half(angle) / step;
    if (index - index.round()).abs() * step.abs() < 1.1e-6 {
        index = index.round();
    }
    half(step * (index.floor() + 1.) - angle)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    /// Not for the angle.
    Pass,
    Edit,
    Accept,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rotation {
    pub ids: Vec<u64>,
    pub pivot: XY,
    initial: f64,
    /// Where the pointer was, seen from the pivot.
    ray: f64,
    delta: f64,
    by_mouse: f64,
    pointer: XY,
    text: String,
    caret: usize,
    anchor: usize,
    valid: bool,
}

impl Rotation {
    /// `pointer` is None when it is so near to the pivot that a pixel would swing it wildly.
    pub fn new(ids: Vec<u64>, pivot: XY, initial: f64, pointer: Option<XY>) -> Self {
        let ray = pointer.filter(|p| *p != pivot).map_or(initial, |p| direction(pivot, p));
        Self {
            ids, pivot, initial, ray, delta: 0., by_mouse: 0., pointer: pointer.unwrap_or(pivot),
            text: String::new(), caret: 0, anchor: 0, valid: true,
        }
    }
    pub fn point(&mut self, at: XY) {
        self.pointer = at;
        if at != self.pivot {
            self.by_mouse = half(direction(self.pivot, at) - self.ray);
        }
        if !self.typing() {
            self.delta = self.by_mouse;
        }
    }
    /// A click where the pointer already is keeps the angle that a key gave it.
    pub fn click(&mut self, at: XY) {
        if at != self.pointer {
            self.point(at);
        }
    }
    pub fn step(&mut self, step: f64) {
        self.text.clear();
        (self.caret, self.anchor, self.valid) = (0, 0, true);
        self.delta = half(self.delta + to_next(self.orientation(), step));
    }
    pub fn typing(&self) -> bool {
        !self.text.is_empty()
    }
    /// How far it turns. None when it stays, or what is typed is no angle.
    pub fn turn(&self) -> Option<f64> {
        (self.valid && self.delta.abs() > 5e-7).then_some(self.delta)
    }
    pub fn valid(&self) -> bool {
        self.valid
    }
    pub fn delta(&self) -> f64 {
        self.delta
    }
    pub fn orientation(&self) -> f64 {
        half(self.initial + self.delta)
    }
    /// The ray it began at, and the one it is at.
    pub fn rays(&self) -> [f64; 2] {
        [self.ray, self.ray + self.delta]
    }
    /// How far the pointer is from the pivot.
    pub fn reach(&self) -> f64 {
        (self.pointer[0] - self.pivot[0]).hypot(self.pointer[1] - self.pivot[1])
    }
    pub fn readout(&self) -> String {
        if self.typing() {
            return self.text.clone();
        }
        let v = (self.orientation() * 100.).round() / 100.;
        format!("{}", if v == 0. { 0. } else { v })
    }
    /// What stands before the caret or the marked part, what is marked, and the rest. None unless typed in.
    pub fn parts(&self) -> Option<[String; 3]> {
        let (a, b) = self.marked();
        self.typing().then(|| [&self.text[..a], &self.text[a..b], &self.text[b..]].map(String::from))
    }
    fn marked(&self) -> (usize, usize) {
        (self.anchor.min(self.caret), self.anchor.max(self.caret))
    }
    pub fn select_all(&mut self) {
        self.text = self.readout();
        (self.anchor, self.caret) = (0, self.text.len());
    }
    /// `key` is GPUI's name for it, `typed` the character it makes.
    pub fn key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>) -> Pressed {
        if cmd {
            if key == "a" {
                self.select_all();
                return Pressed::Edit;
            }
            return Pressed::Pass;
        }
        let (mut first, mut last) = self.marked();
        let mut put = "";
        match key {
            "escape" => return Pressed::Cancel,
            "enter" => return if self.valid { Pressed::Accept } else { Pressed::Edit },
            "home" | "end" | "left" | "right" => {
                if !self.typing() {
                    return Pressed::Pass;
                }
                self.caret = match key {
                    "home" => 0,
                    "end" => self.text.len(),
                    "left" if !shift && first != last => first,
                    "right" if !shift && first != last => last,
                    "left" => self.caret.saturating_sub(1),
                    _ => (self.caret + 1).min(self.text.len()),
                };
                if !shift {
                    self.anchor = self.caret;
                }
                return Pressed::Edit;
            }
            "backspace" | "delete" => {
                // It never deletes parts of the board meanwhile.
                if !self.typing() {
                    return Pressed::Edit;
                }
                if first == last {
                    match key {
                        "backspace" if first > 0 => first -= 1,
                        "delete" if last < self.text.len() => last += 1,
                        // At the end it clears all.
                        "delete" => first = 0,
                        _ => return Pressed::Edit,
                    }
                }
            }
            _ => match typed {
                Some(",") => put = ".",
                Some(c) if c.len() == 1 && c.contains(|c: char| c.is_ascii_digit() || matches!(c, '.' | '+' | '-')) => put = c,
                _ => return Pressed::Pass,
            },
        }
        let next = format!("{}{put}{}", &self.text[..first], &self.text[last..]);
        if next.len() > 16 || next.chars().skip(1).any(|c| matches!(c, '+' | '-')) || next.matches('.').count() > 1 {
            return Pressed::Edit;
        }
        self.text = next;
        self.caret = first + put.len();
        self.anchor = self.caret;
        let degrees = self.text.parse::<f64>();
        self.valid = !self.typing() || degrees.is_ok();
        if !self.typing() {
            self.delta = self.by_mouse;
        } else if let Ok(degrees) = degrees {
            self.delta = half(degrees - self.initial);
        }
        Pressed::Edit
    }
}

/// How something in the hand is held: turned over from left to right or not, then turned, both about `about`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Twist {
    pub about: XY,
    pub over: bool,
    pub turn: f64,
    /// How often its items went to each other's places first, in the order in which they were chosen.
    pub swaps: usize,
}
impl Twist {
    pub fn new(about: XY) -> Self {
        Self { about, over: false, turn: 0., swaps: 0 }
    }
    pub fn turn(&mut self, by: f64) {
        self.turn = half(self.turn + by);
    }
    /// Turning over from top to bottom is the same from left to right and half a turn.
    pub fn flip(&mut self, how: Mirror) {
        self.over = !self.over;
        self.turn = half(if how == Mirror::Vertical { 180. } else { 0. } - self.turn);
    }
    /// What stood at `angle` before.
    pub fn stands(&self, angle: f64) -> f64 {
        half(self.turn + if self.over { 180. - angle } else { angle })
    }
    pub fn point(&self, p: XY) -> XY {
        spin(if self.over { [2. * self.about[0] - p[0], p[1]] } else { p }, self.about, self.turn)
    }
    pub fn shape(&self, shape: &Shape) -> Shape {
        if self.over { turned(&mirrored(shape, self.about[0]), self.about, self.turn) } else { turned(shape, self.about, self.turn) }
    }
}

fn mirrored(shape: &Shape, x: f64) -> Shape {
    let m = |p: &XY| [2. * x - p[0], p[1]];
    match shape {
        Shape::Line(a, b, w) => Shape::Line(m(a), m(b), *w),
        Shape::Circle(p, r, w) => Shape::Circle(m(p), *r, *w),
        Shape::Polygon(v, w) => Shape::Polygon(v.iter().map(m).collect(), *w),
        Shape::Text(p, s, h, a) => Shape::Text(m(p), s.clone(), *h, -a),
        Shape::Strokes(lines, w, h, s) => Shape::Strokes(lines.iter().map(|l| l.iter().map(m).collect()).collect(), *w, *h, s.clone()),
        Shape::Rect(p, s, a, r) => Shape::Rect(m(p), *s, -a, *r),
        Shape::Arc(p, r, a, s, w) => Shape::Arc(m(p), *r, 180. - a, -s, *w),
    }
}

pub fn turned(shape: &Shape, pivot: XY, by: f64) -> Shape {
    let m = |p: &XY| spin(*p, pivot, by);
    match shape {
        Shape::Line(a, b, w) => Shape::Line(m(a), m(b), *w),
        Shape::Circle(p, r, w) => Shape::Circle(m(p), *r, *w),
        Shape::Polygon(v, w) => Shape::Polygon(v.iter().map(m).collect(), *w),
        Shape::Text(p, s, h, a) => Shape::Text(m(p), s.clone(), *h, a + by),
        Shape::Strokes(lines, w, h, s) => Shape::Strokes(lines.iter().map(|l| l.iter().map(m).collect()).collect(), *w, *h, s.clone()),
        Shape::Rect(p, s, a, r) => Shape::Rect(m(p), *s, a + by, *r),
        Shape::Arc(p, r, a, s, w) => Shape::Arc(m(p), *r, a + by, *s, *w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const PIVOT: XY = [20., 30.];
    fn ray(angle: f64) -> XY {
        spin([PIVOT[0] + 5., PIVOT[1]], PIVOT, angle)
    }
    fn near(a: f64, b: f64) {
        assert!(half(a - b).abs() < 1e-6, "{a} is not {b}");
    }
    fn press(r: &mut Rotation, keys: &str) {
        for c in keys.chars() {
            let c = c.to_string();
            assert_eq!(r.key(&c, false, false, Some(&c)), Pressed::Edit);
        }
    }

    #[test]
    fn what_is_in_the_hand_turns_and_flips() {
        let near2 = |a: XY, b: XY| assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9, "{a:?} is not {b:?}");
        let p = [23., 34.];
        // One after the other on the point itself, and all at once.
        let steps: [(f64, Option<Mirror>); 6] = [(30., None), (0., Some(Mirror::Horizontal)), (45., None), (0., Some(Mirror::Vertical)), (-100., None), (0., Some(Mirror::Vertical))];
        let (mut t, mut q) = (Twist::new(PIVOT), p);
        for (by, flip) in steps {
            match flip {
                Some(Mirror::Horizontal) => q[0] = 2. * PIVOT[0] - q[0],
                Some(Mirror::Vertical) => q[1] = 2. * PIVOT[1] - q[1],
                None => q = spin(q, PIVOT, by),
            }
            match flip {
                Some(how) => t.flip(how),
                None => t.turn(by),
            }
            near2(t.point(p), q);
            // A line that stood at 20 degrees.
            let end = spin([p[0] + 5., p[1]], p, 20.);
            near(t.stands(20.), direction(t.point(p), t.point(end)));
            // An arc goes through the same points.
            let Shape::Arc(c, r, start, sweep, _) = t.shape(&Shape::Arc(p, 2., 10., 60., 0.1)) else { panic!() };
            for part in [0., 0.5, 1.] {
                near2(spin([c[0] + r, c[1]], c, start + sweep * part), t.point(spin([p[0] + 2., p[1]], p, 10. + 60. * part)));
            }
        }
        t.flip(Mirror::Vertical);
        assert!(!t.over);
    }

    // The cases of KiCad's test_interactive_rotation.cpp.
    #[test]
    fn it_follows_the_pointer_from_where_that_began() {
        let mut r = Rotation::new(vec![1], PIVOT, -15., Some(ray(170.)));
        r.point(ray(-166.3));
        near(r.turn().unwrap(), 23.7);
        near(r.orientation(), 8.7);
        assert_eq!(r.readout(), "8.7");
    }
    #[test]
    fn a_step_goes_to_the_next_multiple_both_ways() {
        for step in [90., 45.] {
            for sign in [1., -1.] {
                for start in [23.7, -23.7, 0., step, -step, 180., -179.9, 179.9] {
                    let mut r = Rotation::new(vec![1], PIVOT, start, None);
                    let target = sign * step * ((sign * start / step).floor() + 1.);
                    r.step(sign * step);
                    near(r.orientation(), target);
                    near(r.delta(), target - start);
                    near(to_next(start, sign * step), target - start);
                    r.step(sign * step);
                    near(r.orientation(), target + sign * step);
                    r.step(-sign * step);
                    near(r.orientation(), target);
                }
            }
        }
        // A board keeps six digits, and a snapped angle read from it is there already.
        near(to_next(59.9999999, 30.), 30.);
        assert!((to_next(89.99995, 90.) - 5e-5).abs() < 1e-9 && (to_next(90.00005, -90.) + 5e-5).abs() < 1e-9);
    }
    #[test]
    fn steps_and_the_pointer_take_turns() {
        let mut r = Rotation::new(vec![1], PIVOT, 10., None);
        r.point(ray(23.7));
        near(r.orientation(), 23.7);
        for (step, there) in [(45., 45.), (45., 90.), (-45., 45.)] {
            r.step(step);
            near(r.orientation(), there);
        }
        // A click without a further move keeps the step.
        r.click(ray(23.7));
        near(r.orientation(), 45.);
        r.point(ray(-20.));
        r.point(PIVOT);
        near(r.orientation(), -20.);
        r.step(-90.);
        near(r.orientation(), -90.);
    }
    #[test]
    fn a_typed_angle_is_where_it_ends_up() {
        let mut r = Rotation::new(vec![1], PIVOT, 90., Some(ray(20.)));
        r.point(ray(30.));
        assert_eq!(r.readout(), "100");
        press(&mut r, "3");
        near(r.orientation(), 3.);
        press(&mut r, "7.");
        assert_eq!(r.readout(), "37.");
        near(r.orientation(), 37.);
        press(&mut r, "5");
        r.point(ray(135.));
        near(r.orientation(), 37.5);
        near(r.turn().unwrap(), -52.5);
        // Misplaced signs and a second point are not taken.
        press(&mut r, "-.");
        assert_eq!(r.readout(), "37.5");
        for _ in 0..4 {
            assert_eq!(r.key("backspace", false, false, None), Pressed::Edit);
        }
        near(r.orientation(), 90. + 115.);
        press(&mut r, "-");
        assert_eq!((r.valid(), r.turn(), r.key("enter", false, false, None)), (false, None, Pressed::Edit));
        press(&mut r, "45");
        near(r.orientation(), -45.);
        assert_eq!(r.key("enter", false, false, None), Pressed::Accept);
        assert_eq!(r.key("a", true, false, None), Pressed::Edit);
        assert_eq!(r.parts().unwrap(), ["", "-45", ""]);
        press(&mut r, ",");
        assert_eq!(r.readout(), ".");
        assert_eq!(r.key("escape", false, false, None), Pressed::Cancel);
        assert_eq!(r.key("r", false, false, Some("r")), Pressed::Pass);
    }
    #[test]
    fn nothing_turns_by_nothing() {
        let mut r = Rotation::new(vec![1], PIVOT, 0., Some(ray(10.)));
        r.point(ray(10.));
        assert_eq!(r.turn(), None);
        press(&mut r, "360");
        assert_eq!(r.turn(), None);
        // Deleting in an empty field does nothing, least of all to the board.
        let mut r = Rotation::new(vec![1], PIVOT, 0., None);
        assert_eq!((r.key("delete", false, false, None), r.typing()), (Pressed::Edit, false));
    }
    #[test]
    fn shapes_turn_counterclockwise() {
        assert_eq!(direction([0., 0.], [0., -2.]), 90.);
        let Shape::Line(a, b, _) = turned(&Shape::Line([1., 0.], [2., 0.], 0.1), [0., 0.], 90.) else { panic!() };
        assert!((a[1] + 1.).abs() < 1e-9 && (b[1] + 2.).abs() < 1e-9);
        assert_eq!(turned(&Shape::Rect([0., 0.], [2., 1.], 10., 0.), [0., 0.], 20.), Shape::Rect([0., 0.], [2., 1.], 30., 0.));
    }
}
