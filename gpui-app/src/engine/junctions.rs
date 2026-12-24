//! Draw implicit junctions in older schematics without changing the document.
//! A pin or wire end can split a segment. Two wires crossing in their interiors
//! have no shared endpoint and must not appear electrically connected.
use super::*;

type Point = (i64, i64);

// See eeschema.erc.CURRENT_VERSION. The file version cannot change on a scene refresh.
pub(super) fn legacy(source: &[u8]) -> bool {
    let header = String::from_utf8_lossy(&source[..source.len().min(1024)]);
    header
        .split_once("(version")
        .and_then(|(_, rest)| rest.split_once(')'))
        .and_then(|(v, _)| v.trim().parse::<u32>().ok())
        .is_some_and(|v| v < 20261130)
}

fn direction(p: Point, q: Point) -> i32 {
    ((q.1 as f64 - p.1 as f64)
        .atan2(q.0 as f64 - p.0 as f64)
        .to_degrees()
        .round() as i32)
        .rem_euclid(360)
}

#[derive(Default)]
pub(super) struct Contacts {
    ends: BTreeMap<Point, BTreeMap<i32, u32>>,
    segments: Vec<(Point, Point, u32)>,
}

impl Contacts {
    pub(super) fn wire(&mut self, a: Point, b: Point, owner: u32) {
        if a == b {
            return;
        }
        self.segments.push((a.min(b), a.max(b), owner));
        for (p, q) in [(a, b), (b, a)] {
            self.ends
                .entry(p)
                .or_default()
                .insert(direction(p, q), owner);
        }
    }

    pub(super) fn dots(mut self, items: &[Raw], wires: &[(Item, u32)]) -> Vec<(Item, u32)> {
        let mut pins = BTreeSet::new();
        for item in items {
            let p = (item.at_x, item.at_y);
            match item.kind {
                KB_ITEM_PIN | KB_ITEM_SHEET_PIN => {
                    pins.insert(p);
                    self.ends.entry(p).or_default();
                }
                KB_ITEM_JUNCTION => {
                    self.ends.remove(&p);
                }
                _ => {}
            }
        }
        // Split only at an existing contact. Range queries avoid comparing every
        // pin to every wire in large schematics.
        for (a, b, owner) in self.segments {
            for (&p, ends) in self.ends.range_mut(a..b) {
                if p == a || p.1 < a.1.min(b.1) || p.1 > a.1.max(b.1) {
                    continue;
                }
                let dx = |p: Point| p.0 as i128 - a.0 as i128;
                let dy = |p: Point| p.1 as i128 - a.1 as i128;
                if dx(b)
                    .checked_mul(dy(p))
                    .is_some_and(|v| Some(v) == dy(b).checked_mul(dx(p)))
                {
                    ends.insert(direction(p, a), owner);
                    ends.insert(direction(p, b), owner);
                }
            }
        }
        // Keep the wire's colour and identity for net highlighting and picking.
        let by_owner: HashMap<_, _> = wires.iter().map(|(item, owner)| (*owner, item)).collect();
        self.ends
            .into_iter()
            .filter_map(|(p, ends)| {
                if ends.len() + usize::from(pins.contains(&p)) < 3 {
                    return None;
                }
                let owner = *ends.values().next()?;
                let wire = by_owner.get(&owner)?;
                Some((
                    Item {
                        id: wire.id,
                        layer: KB_LAYER_JUNCTION as i32,
                        color: wire.color,
                        shape: Shape::Circle(xy(p.0, p.1), 0.4572, 0.),
                    },
                    owner,
                ))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn endpoints_only_and_explicit_dots_take_precedence() {
        let wires = [(
            Item {
                id: 1,
                layer: KB_LAYER_WIRE as i32,
                color: 17,
                shape: Shape::Line([0.; 2], [1.; 2], 0.1),
            },
            0,
        )];
        let mut c = Contacts::default();
        c.wire((-1, 0), (1, 0), 0);
        c.wire((0, -1), (0, 1), 0);
        assert!(c.dots(&[], &wires).is_empty());
        let mut tee = Contacts::default();
        tee.wire((-1, 0), (1, 0), 0);
        tee.wire((0, 0), (0, 1), 0);
        assert_eq!(tee.dots(&[], &wires).len(), 1);
        assert!(legacy(b"(kicad_sch (version 20260306))"));
        assert!(!legacy(b"(kicad_sch (version 20261130))"));
        for (kind, count) in [(KB_ITEM_PIN, 1), (KB_ITEM_WIRE, 0), (KB_ITEM_JUNCTION, 0)] {
            let mut c = Contacts::default();
            c.wire((0, 0), (1, 0), 0);
            c.wire((0, 0), (0, 1), 0);
            c.wire((0, 1), (0, 0), 0);
            if kind == KB_ITEM_JUNCTION {
                c.wire((0, 0), (-1, 0), 0);
            }
            assert_eq!(
                c.dots(
                    &[Raw {
                        kind,
                        ..Raw::default()
                    }],
                    &wires
                )
                .len(),
                count
            );
        }
    }

    #[test]
    #[ignore = "KB_JUNCTION_FIXTURES with schematic and KiCad SVG paths"]
    fn schematic_junctions_match_svg() {
        let root = PathBuf::from(std::env::var_os("KB_JUNCTION_FIXTURES").unwrap());
        let circle =
            regex::Regex::new(r#"<circle cx="([0-9.]+)" cy="([0-9.]+)" r="0\.4572""#).unwrap();
        let mut bad = 0;
        for (folder, stem, sheets) in [
            ("fcc", "usb-test-board", "sch/USB_Output=USB_Output"),
            (
                "fm1",
                "fm1_main",
                "audio=Audio,controls=Controls,display=Display,mcu=MCU,midi=MIDI in,power=Power",
            ),
            (
                "qpp",
                "quad_power_profiler",
                "adc=Acquisition,channel=Channel 4,connectors=Connectors,esr=ESR 1,logic=Logic inputs,mcu=MCU,power=Power",
            ),
        ] {
            for (file, title) in std::iter::once((stem, ""))
                .chain(sheets.split(',').map(|s| s.split_once('=').unwrap()))
            {
                let prefix = if title.is_empty() { "" } else { "-" };
                let svg = fs::read_to_string(
                    root.join(format!("tmp/ts-{folder}/{stem}{prefix}{title}.svg")),
                )
                .unwrap();
                let key = |v: f64| (v * 10000.).round() as i64;
                let expected: BTreeSet<_> = svg
                    .split("<g style=")
                    .filter(|group| {
                        group
                            .split_once('>')
                            .is_some_and(|(style, _)| style.contains("stroke:none"))
                    })
                    .flat_map(|group| circle.captures_iter(group))
                    .map(|c| (key(c[1].parse().unwrap()), key(c[2].parse().unwrap())))
                    .collect();
                let mut doc =
                    Document::open(&root.join(format!("{folder}/{file}.kicad_sch"))).unwrap();
                let scene = doc.scene().unwrap();
                let got: BTreeSet<_> = scene
                    .items()
                    .iter()
                    .filter_map(|i| match i.shape {
                        Shape::Circle([x, y], _, _) if i.layer == KB_LAYER_JUNCTION as i32 => {
                            Some((key(x), key(y)))
                        }
                        _ => None,
                    })
                    .collect();
                eprintln!(
                    "{file} {} missing {:?} extra {:?}",
                    expected.len(),
                    &expected - &got,
                    &got - &expected
                );
                if got != expected {
                    bad += 1;
                }
            }
        }
        assert_eq!(bad, 0);
    }
}
