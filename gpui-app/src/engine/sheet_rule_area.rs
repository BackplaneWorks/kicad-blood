//! KiCad stores the rule flags on a wrapper and the identity on its polyline.
//! The closing edge is implicit and must not be doubled on save.
use super::*;
use crate::editors::sexpr::{Sexpr, atom, list, num};

pub(super) fn make(points: &[XY]) -> R<Sexpr> {
    let mut vertices = Vec::with_capacity(points.len());
    for &[x, y] in points {
        vertices.push([units(x)?, units(y)?]);
    }
    vertices.dedup();
    if vertices.len() > 1 && vertices.first() == vertices.last() {
        vertices.pop();
    }
    if vertices.len() < 3 {
        return Err("A rule area needs three distinct corners".into());
    }
    let area: i128 = vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .map(|(a, b)| i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0]))
        .sum();
    if area == 0 {
        return Err("The rule area encloses no space".into());
    }
    let xy = vertices
        .into_iter()
        .map(|p| list("xy", p.map(|v| num(mm(v)))));
    let outline = list(
        "polyline",
        [
            list("pts", xy),
            list(
                "stroke",
                [list("width", [num(0.)]), list("type", [atom("dash")])],
            ),
            list("fill", [list("type", [atom("none")])]),
            board_edits::fresh(),
        ],
    );
    Ok(list("rule_area", [outline]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_owns_the_identity_and_closes_implicitly() {
        let line = [[0., 0.], [1., 1.], [2., 2.]];
        assert!(make(&line).is_err());
        let n = make(&[[0., 0.], [1., 0.], [1., 1.], [1., 1.], [0., 0.]]).unwrap();
        assert_eq!(n.at(&["polyline", "pts"]).unwrap().all("xy").count(), 3);
        assert!(n.get("uuid").is_none());
        assert!(board_edits::identity(&n).is_some());
    }

    #[test]
    #[ignore = "requires KICAD_BLOOD_LIB with nested rule area UUID support and KICAD_TEST_SHEET"]
    fn rule_area_roundtrip() {
        use crate::editors::tools::{Edit, ZoneSpec};
        let mut doc = Document::open(&PathBuf::from(
            std::env::var_os("KICAD_TEST_SHEET").unwrap(),
        ))
        .unwrap();
        let original = doc.text().unwrap();
        let added = doc
            .apply(&Edit::Zone {
                layer: String::new(),
                points: vec![[10., 10.], [30., 10.], [30., 30.], [10., 30.]],
                spec: ZoneSpec {
                    keepout: Some(Default::default()),
                    ..Default::default()
                },
            })
            .unwrap();
        let id = added[0];
        let created = doc.text().unwrap();
        let style = |doc: &mut Document| {
            doc.properties(id)
                .unwrap()
                .into_iter()
                .find(|f| f.0 == "Line style")
                .unwrap()
                .1
        };
        assert_eq!(style(&mut doc), "dash");
        doc.apply(&Edit::SetProperty {
            id,
            key: "Line style".into(),
            value: "dot".into(),
        })
        .unwrap();
        assert_eq!(style(&mut doc), "dot");
        doc.apply(&Edit::Move {
            ids: vec![id],
            delta: [1.27, 0.],
        })
        .unwrap();
        assert_eq!(style(&mut doc), "dot");
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == created);
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == original);
    }
}
