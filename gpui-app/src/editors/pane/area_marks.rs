//! Rule-area marks for the in-memory Symbol Fields Table. Match eeschema's
//! partial intersection with the placed unit's graphics and pin bounding box.
//! Leave the base and per-instance flags alone so editing another column
//! never writes a derived exclusion back to a symbol.
use super::{HashMap, Inherited, MARKS, Sexpr};
use crate::editors::schematic_review::transform_pin;
type Pt = [f64; 2];

pub(in super::super) struct Areas<'a> {
    marked: Vec<(Vec<Pt>, Inherited)>,
    library: HashMap<String, &'a Sexpr>,
}

fn points(node: &Sexpr) -> impl Iterator<Item = Pt> + '_ {
    node.get("pts")
        .into_iter()
        .flat_map(|p| p.all("xy"))
        .filter_map(|p| Some([p.num(0)?, p.num(1)?]))
}

/// Endpoints and stationary points suffice because sheet symbols turn by
/// quarter turns. The library stores the centre Y-up but angles Y-down.
fn ellipse_extrema(item: &Sexpr, mut take: impl FnMut(Pt)) {
    use crate::editors::corners::Oval;
    let Some([x, y]) = item.xy("center") else {
        return;
    };
    let value = |key| item.get(key).and_then(|n| n.num(0)).unwrap_or_default();
    let oval = Oval {
        center: [x, -y],
        long: value("major_radius"),
        short: value("minor_radius"),
        turn: value("rotation_angle"),
        part: (item.key() == "ellipse_arc").then(|| [value("start_angle"), value("end_angle")]),
    };
    let (s, c) = oval.turn.to_radians().sin_cos();
    let mut emit = |angle| {
        let [u, v] = oval.at(angle);
        take([u, -v]);
    };
    let [from, to] = oval.part.unwrap_or([0., 360.]);
    if oval.part.is_some() {
        emit(from);
        emit(to);
    }
    let sweep = if (to - from).abs() >= 360. {
        360.
    } else {
        (to - from).rem_euclid(360.)
    };
    let dx = (-oval.short * s).atan2(oval.long * c).to_degrees();
    let dy = (oval.short * c).atan2(oval.long * s).to_degrees();
    for angle in [dx, dx + 180., dy, dy + 180.] {
        if (angle - from).rem_euclid(360.) <= sweep {
            emit(angle);
        }
    }
}

// Clip each edge to the box. If none touches, the box is either entirely
// inside or entirely outside, decided by a ray from its lower corner.
fn intersects(poly: &[Pt], lo: Pt, hi: Pt) -> bool {
    let mut inside = false;
    for (a, b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (mut start, mut end) = (0_f64, 1_f64);
        for i in 0..2 {
            let d = b[i] - a[i];
            if d == 0. {
                if a[i] < lo[i] || a[i] > hi[i] {
                    end = -1.;
                }
            } else {
                let l = (lo[i] - a[i]) / d;
                let h = (hi[i] - a[i]) / d;
                start = start.max(l.min(h));
                end = end.min(l.max(h));
            }
        }
        if start <= end {
            return true;
        }
        if (a[1] > lo[1]) != (b[1] > lo[1])
            && lo[0] < a[0] + (lo[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            inside = !inside;
        }
    }
    inside
}

impl<'a> Areas<'a> {
    pub(in super::super) fn read(sheet: &'a Sexpr) -> Self {
        let mut marked = vec![];
        for a in sheet.all("rule_area") {
            let flags = Inherited(std::array::from_fn(|i| {
                let m = &MARKS[i];
                a.get(m.key).is_some_and(|v| v.arg(0) == m.on)
            }));
            if flags == Inherited::default() {
                continue;
            }
            if let Some(line) = a.get("polyline") {
                let poly = points(line).collect::<Vec<_>>();
                if poly.len() >= 3 {
                    marked.push((poly, flags));
                }
            }
        }
        let mut library = HashMap::new();
        if !marked.is_empty()
            && let Some(lib) = sheet.get("lib_symbols")
        {
            library.extend(lib.all("symbol").map(|s| (s.arg(0), s)));
        }
        Self { marked, library }
    }

    fn apply(&self, lo: Pt, hi: Pt, mut flags: Inherited) -> Inherited {
        for (poly, marks) in &self.marked {
            if intersects(poly, lo, hi) {
                for (value, force) in flags.0.iter_mut().zip(marks.0) {
                    *value |= force;
                }
            }
        }
        flags
    }

    pub(super) fn block(&self, node: &Sexpr, flags: Inherited) -> Inherited {
        let Some(at) = node.xy("at") else {
            return flags;
        };
        let size = node.xy("size").unwrap_or_default();
        self.apply(at, [at[0] + size[0], at[1] + size[1]], flags)
    }

    pub(in super::super) fn symbol(
        &self,
        node: &Sexpr,
        id: &str,
        unit: u32,
        flags: Inherited,
    ) -> Inherited {
        if self.marked.is_empty() {
            return flags;
        }
        let Some(at) = node.xy("at") else {
            return flags;
        };
        let Some(lib) = self.library.get(id) else {
            return self.apply(at, at, flags);
        };
        let mirror = node.get("mirror").map(|m| m.arg(0)).unwrap_or_default();
        let angle = node.get("at").and_then(|a| a.num(2)).unwrap_or_default();
        let style = node
            .get("body_style")
            .or_else(|| node.get("convert"))
            .and_then(|n| n.num(0))
            .unwrap_or(1.) as u32;
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        let mut take = |p| {
            let pos = transform_pin(at, angle, mirror == "x", mirror == "y", p);
            for i in 0..2 {
                let x = (pos[i] * 1e6).round() / 1e6;
                lo[i] = lo[i].min(x);
                hi[i] = hi[i].max(x);
            }
        };
        for body in lib.all("symbol") {
            let name = body.arg(0);
            let mut suffix = name.rsplit('_');
            let mut next = || {
                suffix
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .unwrap_or(0)
            };
            let (s, u) = (next(), next());
            if (u != 0 && unit != 0 && u != unit) || (s != 0 && style != 0 && s != style) {
                continue;
            }
            for item in body.items() {
                match item.key() {
                    "pin" => {
                        if let Some([x, y]) = item.xy("at") {
                            let length = item
                                .get("length")
                                .and_then(|p| p.num(0))
                                .unwrap_or_default();
                            let (sin, cos) = item
                                .get("at")
                                .and_then(|p| p.num(2))
                                .unwrap_or_default()
                                .to_radians()
                                .sin_cos();
                            take([x, y]);
                            take([x + length * cos, y + length * sin]);
                        }
                    }
                    "rectangle" | "arc" => {
                        for key in ["start", "mid", "end"] {
                            if let Some(p) = item.xy(key) {
                                take(p);
                            }
                        }
                    }
                    "ellipse" | "ellipse_arc" => ellipse_extrema(item, &mut take),
                    "circle" => {
                        if let Some([x, y]) = item.xy("center") {
                            let r = item
                                .get("radius")
                                .and_then(|p| p.num(0))
                                .unwrap_or_default();
                            take([x - r, y - r]);
                            take([x + r, y + r]);
                        }
                    }
                    "polyline" | "bezier" => points(item).for_each(&mut take),
                    _ => {}
                }
            }
        }
        if lo[0].is_finite() {
            self.apply(lo, hi, flags)
        } else {
            self.apply(at, at, flags)
        }
    }
}

#[test]
fn concave_area_includes_edges_and_ignores_the_notch() {
    let p = [[0., 0.], [3., 0.], [3., 1.], [1., 1.], [1., 3.], [0., 3.]];
    assert!(!intersects(&p, [1.1, 1.1], [2., 2.]));
    assert!(intersects(&p, [1., 2.], [2., 2.]));
    assert!(intersects(&p, [0.1, 0.1], [0.2, 0.2]));
    assert!(intersects(&p, [-1., -2.], [4., 5.]));
}

#[test]
fn area_flags_follow_geometry_and_sheet_instances_without_stamping_parts() {
    use super::super::{BOM, DNP, collect_variant, sexpr};
    use std::path::Path;
    let top = sexpr::parse(
        r#"(kicad_sch
      (rule_area (dnp yes) (on_board no) (polyline (pts (xy 0 0)(xy 10 0)(xy 10 10)(xy 0 10))))
      (sheet (at 9 8)(size 5 5)(uuid a))
      (sheet (at 19 8)(size 5 5)(uuid b)))"#,
    )
    .unwrap();
    let sub=sexpr::parse(r#"(kicad_sch
      (rule_area (in_bom no)(exclude_from_sim yes)(polyline (pts (xy 0 0)(xy 10 0)(xy 10 10)(xy 0 10))))
      (lib_symbols (symbol "x:R"
        (symbol "R_1_1" (pin passive line (at 0 0 0)(length 3)))
        (symbol "R_2_1" (circle (center 0 0)(radius 0.5)))))
      (symbol (at 5 12 90)(unit 1)(lib_id "x:R")(uuid x)(property "Reference" "R1")
        (instances (project "p" (path "/r/a" (reference "R1")(unit 1)) (path "/r/b" (reference "R2")(unit 2))))))"#).unwrap();
    let sheets = vec![("root".into(), top), ("child".into(), sub)];
    for variant in ["", "Alt"] {
        let (symbols, parts) = collect_variant(
            &sheets,
            |path| {
                if path == Path::new("root") {
                    vec!["/r".into()]
                } else {
                    vec!["/r/a".into(), "/r/b".into()]
                }
            },
            "p",
            &serde_json::json!({}),
            variant,
        );
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].inherited, Inherited([true; 4]));
        assert_eq!(parts[1].inherited, Inherited::default());
        assert!(
            symbols
                .iter()
                .all(|s| !s.values.contains_key(DNP) && !s.values.contains_key(BOM))
        );
    }
}

#[test]
fn partial_ellipses_use_only_extrema_in_the_sweep() {
    use crate::editors::sexpr::parse;
    let arc=parse("(ellipse_arc (center 12 3) (major_radius 4) (minor_radius 1) (rotation_angle 90) (start_angle 315) (end_angle 45))").unwrap();
    let mut pts = vec![];
    ellipse_extrema(&arc, |p| pts.push(p));
    assert_eq!(pts.len(), 3);
    assert!(pts.iter().all(|p| p[1] < 0.2));
    assert!(pts.iter().any(|p| (p[1] + 1.).abs() < 1e-9));
    let sheet=parse(r#"(kicad_sch
       (rule_area (dnp yes) (polyline (pts (xy 3.5 -1)(xy 5 -1)(xy 5 1)(xy 3.5 1))))
       (lib_symbols (symbol "x:A" (symbol "A_1_1" (ellipse (center 0 0) (major_radius 5) (minor_radius 1) (rotation_angle 45))))))"#).unwrap();
    let areas = Areas::read(&sheet);
    for (x, expected) in [(0., true), (-0.2, false)] {
        let symbol = parse(&format!("(symbol (at {x} 0 0))")).unwrap();
        assert_eq!(
            areas.symbol(&symbol, "x:A", 1, Inherited::default()).0[0],
            expected
        );
    }
}
