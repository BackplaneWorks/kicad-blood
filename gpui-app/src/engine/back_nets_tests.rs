use super::*;
use crate::editors::sexpr::parse;

#[test]
fn pins_on_one_another_have_several_numbers() {
    assert_eq!(stacked("7"), ["7"]);
    assert_eq!(stacked("[1,3-5]"), ["1", "3", "4", "5"]);
    assert_eq!(stacked("[A1-A3, B2]"), ["A1", "A2", "A3", "B2"]);
    assert_eq!(stacked("[x-y]"), ["x-y"]);
}

#[test]
fn a_label_faces_away_from_the_body() {
    let lib = parse(r#"(symbol "R" (symbol "R_1_1" (pin passive line (at -5 0 0) (name "") (number "1"))) (symbol "R_2_1" (pin passive line (at 9 9 0) (number "2"))) (symbol "R_1_2" (pin passive line (at 8 8 0) (number "3"))))"#).unwrap();
    let says = |at: &str| {
        let s = parse(&format!("(symbol (at {at}))")).unwrap();
        let p = pins(&lib, &s, 1);
        assert_eq!(p.len(), 1);
        let l = label("N", p[0].at, p[0].away, 1.27);
        (l.xy("at").unwrap(), l.get("at").unwrap().num(2).unwrap(), l.at(&["effects", "justify"]).unwrap().arg(0))
    };
    assert_eq!(says("10 10 0"), ([5., 10.], 180., "right".into()));
    assert_eq!(says("10 10 90"), ([10., 15.], 270., "right".into()));
    assert_eq!(says("10 10 180"), ([15., 10.], 0., "left".into()));
    assert_eq!(says("10 10 270"), ([10., 5.], 90., "left".into()));
    assert_eq!(says("10 10 0) (mirror y"), ([15., 10.], 0., "left".into()));
}
