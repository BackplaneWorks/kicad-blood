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

/// The letters of a sheet or board in fonts of the computer, for comparing them with what KiCad plots.
#[test]
#[ignore = "requires KICAD_TEST_FILE, DejaVu Sans and the real Blood library"]
fn letters_in_fonts_of_the_computer() {
    let file = PathBuf::from(std::env::var_os("KICAD_TEST_FILE").unwrap());
    let began = std::time::Instant::now();
    let mut doc = Document::open(&file).unwrap();
    let scene = doc.scene().unwrap();
    println!("note: opened in {:?}", began.elapsed());
    let mut n = 0;
    for i in scene.items() {
        if let Shape::Polygon(v, w) = &i.shape && *w == 0. && v.len() > 4 {
            let b = i.bounds();
            println!("ring {:.4} {:.4} {:.4} {:.4} {:08x}", b[0], b[1], b[2], b[3], i.color);
            n += 1;
        }
        if let Shape::Strokes(lines, _, _, words) = &i.shape {
            let all = || lines.iter().flatten();
            let side = |k: usize, f: fn(f64, f64) -> f64, from| all().map(|p| p[k]).fold(from, f);
            println!("words {:.4} {:.4} {:.4} {:.4} {words:?}", side(0, f64::min, f64::MAX), side(1, f64::min, f64::MAX), side(0, f64::max, f64::MIN), side(1, f64::max, f64::MIN));
        }
    }
    assert!(n > 0 || std::env::var_os("KICAD_TEST_PLAIN").is_some());
}

/// More texts in one drawing than are kept: all of them stay until the next one, and what that does not use goes.
#[test]
fn letters_of_one_drawing_are_kept_together() {
    let key = |n: i64| Asked { text: n.to_string(), face: "Lato".into(), width: 1, height: 1, angle: 0, spacing: 0, flags: 0, brought: 0 };
    let mut fonts = Fonts::default();
    let put = |fonts: &mut Fonts, all: &[i64]| all.iter().for_each(|n| {
        let now = fonts.drawing;
        fonts.drawn.get_mut().entry(key(*n)).or_default().1 = now;
    });
    put(&mut fonts, &[1, 2, 3]);
    fonts.tidy(2);
    assert_eq!(fonts.drawn.get_mut().len(), 3);
    put(&mut fonts, &[3, 4]);
    fonts.tidy(2);
    let mut left: Vec<_> = fonts.drawn.get_mut().keys().map(|k| k.text.clone()).collect();
    left.sort();
    assert_eq!(left, ["3", "4"]);
}

/// A free text on a sheet is level or runs upwards in KiCad, whatever its file says.
#[test]
fn free_texts_on_a_sheet_are_never_on_their_head() {
    for (filed, drawn) in [(0., 0.), (180., 0.), (90., 90.), (270., 90.), (-90., 90.), (45., 0.), (46., 90.), (316., 0.)] {
        assert_eq!(sheet_angle(filed), drawn, "{filed}");
    }
}

/// A font that the board brings along is there for the first text that is given it, too.
#[test]
fn fonts_of_a_board_are_known_before_a_text_uses_them() {
    let file = std::env::temp_dir().join(format!("kb-fonts-{}.kicad_pcb", std::process::id()));
    let own = "(embedded_files (file (name \"a.ttf\") (type font) (data |AAAA|)))";
    for (body, held) in [(own.to_owned(), true), (format!("(footprint \"x\" {own})"), false), (String::new(), false)] {
        std::fs::write(&file, format!("(kicad_pcb (version 20241229) {body})")).unwrap();
        let fonts = Fonts::of_board(&file);
        assert!(fonts.none);
        assert_eq!(fonts.brought.1.contains("a.ttf"), held, "{body}");
    }
    std::fs::remove_file(&file).unwrap();
}
