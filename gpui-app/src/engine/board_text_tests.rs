use super::*;

/// How long all the text of a real board takes, and that every visible one has its letters.
#[test]
#[ignore = "requires KICAD_TEST_BOARD and the real Blood library"]
fn a_board_has_its_letters() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let began = std::time::Instant::now();
    let mut doc = Document::open(&board).unwrap();
    println!("note: opened in {:?}", began.elapsed());
    let scene = doc.scene().unwrap();
    let texts: Vec<_> = scene.items().iter().filter_map(|i| if let Shape::Strokes(l, w, ..) = &i.shape { Some((l, *w)) } else { None }).collect();
    let points: usize = texts.iter().flat_map(|t| t.0.iter()).map(Vec::len).sum();
    println!("note: {} texts, {points} points, {} empty", texts.len(), texts.iter().filter(|t| t.0.is_empty()).count());
    assert!(texts.iter().all(|t| t.1 > 0.));
}

/// A text in a font of the computer: KiCad saved what it looks like, for exactly these words.
#[test]
fn saved_letters_are_used_for_their_own_words() {
    let node = sexpr::parse(r#"(gr_text "Hi" (at 1 1) (render_cache "Hi" 0 (polygon (pts (xy 1 2) (xy 3 4) (xy 5 2)))))"#).unwrap();
    assert_eq!(Doc::outlines(&node, "Hi").unwrap(), [vec![[1., 2.], [3., 4.], [5., 2.]]]);
    assert!(Doc::outlines(&node, "Ho").is_none());
    assert!(Doc::outlines(&sexpr::parse(r#"(gr_text "Hi" (at 1 1))"#).unwrap(), "Hi").is_none());
}

#[test]
fn text_of_a_part_stands_upright() {
    let part = Raw { parent: 0, ..Default::default() };
    let free = Raw { parent: KB_NONE, ..Default::default() };
    for (angle, shown) in [(0., 0.), (90., 90.), (91., -89.), (180., 0.), (270., 90.), (-90., 90.), (315., 315.)] {
        assert_eq!(Doc::upright(part, None, angle), shown, "{angle}");
        assert_eq!(Doc::upright(free, None, angle), angle);
    }
    let own = sexpr::parse("(fp_text user \"A\" (unlocked yes))").unwrap();
    assert_eq!(Doc::upright(part, Some(&own), 180.), 180.);
}

#[test]
fn zero_size_text_skips_stroke_ffi_without_error() {
    let doc = Doc::default();
    let zero = kicad_scene_Prim { x1: 0, y1: 0, ..Default::default() };
    assert!(doc.strokes(&zero, "PIN1", 0.).unwrap().is_empty());
    let zero_w = kicad_scene_Prim { x1: 0, y1: 1_270_000, ..Default::default() };
    assert!(doc.strokes(&zero_w, "PIN1", 0.).unwrap().is_empty());
    std::mem::forget(doc);
}
