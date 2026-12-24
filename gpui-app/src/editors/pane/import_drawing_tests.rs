use super::super::tests::set;
use super::{Form, HOW, Kind, PathBuf, SCALE, UNIT, WIDE, like};

fn form(name: &str, text: &str) -> (tempfile::TempDir, Form) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(name);
    std::fs::write(&file, text).unwrap();
    let mut f = Form::new(Kind::Import, PathBuf::from("a.kicad_pcb"), 1);
    f.ground.origins = vec![("the page's corner".into(), [0.; 2]), ("the drill origin".into(), [10., 20.])];
    f.lay_out_import(["F.Cu", "Edge.Cuts", "F.SilkS"].map(String::from).to_vec(), true, "Edge.Cuts");
    f.take_file(&file);
    (dir, f)
}
fn dxf() -> String {
    "0 SECTION 2 ENTITIES 0 LINE 8 F.Silkscreen 10 0 20 0 11 10 21 0 0 LINE 8 notes 10 0 20 0 11 0 21 20 0 ENDSEC 0 EOF".replace(' ', "\n")
}

#[test]
fn the_form_follows_the_file() {
    let (_dir, mut f) = form("a.dxf", &dxf());
    assert_eq!(f.outcome().unwrap(), "2 items, 10 mm × 20 mm");
    // It names no unit, so one can be chosen.
    set(&mut f, UNIT, "inches");
    f.settle();
    assert_eq!(f.outcome().unwrap(), "2 items, 254 mm × 508 mm");
    set(&mut f, WIDE, "50");
    f.settle();
    assert_eq!(f.outcome().unwrap(), "2 items, 50 mm × 100 mm");
    set(&mut f, WIDE, "");
    set(&mut f, SCALE, "0");
    f.settle();
    assert!(f.outcome().is_err());
    set(&mut f, SCALE, "2");
    // Its silkscreen is known by name, its notes are not.
    set(&mut f, HOW, "the file's layers as chosen below");
    f.settle();
    let (made, place) = f.imported().unwrap();
    assert_eq!((made.items.len(), place), (1, None));
    assert_eq!(made.items[0].get("layer").unwrap().arg(0), "F.SilkS");
}
#[test]
fn it_goes_to_a_point_from_an_origin() {
    let (_dir, mut f) = form("a.dxf", &dxf());
    for (name, to) in [("Place it", "at this point"), ("X", "1"), ("Y", "2"), ("Counted from", "the drill origin")] {
        set(&mut f, name, to);
    }
    f.settle();
    let (made, place) = f.imported().unwrap();
    assert_eq!(place, Some([11., 22.]));
    // The file's y goes up.
    assert_eq!(made.items[1].xy("end"), Some([0., -20.]));
    assert_eq!(made.items[1].get("layer").unwrap().arg(0), "Edge.Cuts");
}
#[test]
fn layers_go_by_either_name() {
    let layers = ["Dwgs.User", "F.SilkS"].map(String::from);
    assert_eq!(["User.Drawings", "f.silks", "F.Silkscreen", "0"].map(|n| like(n, &layers)), [Some(0), Some(1), Some(1), None]);
}

/// Puts KB_DRAWING on KICAD_TEST_BOARD, each layer on its own, and takes it back.
#[test]
#[ignore = "KICAD_TEST_BOARD, KB_DRAWING and KICAD_TEST_OUT"]
fn a_drawing_goes_onto_a_real_board() {
    use super::{Edit, Drawing, Manner};
    use crate::editors::sexpr::{atom, list, quote};
    let env = |name: &str| PathBuf::from(std::env::var_os(name).unwrap());
    let mut doc = crate::engine::Document::open(&env("KICAD_TEST_BOARD")).unwrap();
    let before = doc.text().unwrap();
    let layers: Vec<String> = doc.layers().unwrap().into_iter().map(|l| l.name).collect();
    let drawing = Drawing::open(&env("KB_DRAWING"), 1.).unwrap();
    let to = |l: &str| like(l, &layers).map(|i| layers[i].clone());
    let made = drawing.items(&Manner { board: true, scale: 1., origin: [0.; 2], width: 0.1, layer: &to, gap: 0., group: Some("all") }).unwrap();
    let head = [list("version", [atom("20260306")]), list("generator", [quote("test")]), doc.section("layers").unwrap()];
    let n = made.items.len();
    let text = list("kicad_pcb", head.into_iter().chain(made.items)).to_file();
    let now = std::time::Instant::now();
    crate::engine::glimpse(&text, true).unwrap();
    println!("note: {n} items drawn in {:?}", now.elapsed());
    let now = std::time::Instant::now();
    doc.apply(&Edit::Paste { text, from: [0.; 2], to: [0.; 2], numbers: None }).unwrap();
    println!("note: put in place in {:?}", now.elapsed());
    std::fs::write(env("KICAD_TEST_OUT"), doc.text().unwrap()).unwrap();
    doc.undo().unwrap();
    assert!(doc.text().unwrap() == before, "undo");
}
