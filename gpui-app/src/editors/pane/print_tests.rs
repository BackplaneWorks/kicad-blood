use super::*;
use crate::editors::sexpr;
use core::prelude::v1::test;

fn printing(board: bool, parts: &[(&str, bool)]) -> Printing {
    let parts = parts.iter().map(|(n, on)| (n.to_string(), format!("sheet {n}"), *on)).collect();
    Printing { board, path: "/x/a.kicad_pcb".into(), files: vec!["/x/a.kicad_sch".into(), "/x/b.kicad_sch".into()], themes: themes(None), parts, shown: vec!["F.Cu".into()], copper: vec!["F.Cu".into(), "B.Cu".into()], wide: true, own_scale: TextBox::line("2,5".into()), printers: None, busy: false, note: String::new(), scroll: ScrollHandle::new() }
}
fn words(job: &Job) -> String {
    job.args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
}
fn saved(text: &str) -> Vec<(PathBuf, String)> {
    vec![("/x/a.kicad_pcb".into(), text.into())]
}
fn copy(job: &Job) -> &str {
    let [(_, Some(text))] = &job.copies[..] else { panic!("{:?}", job.copies) };
    text
}
const BOARD: &str = "(kicad_pcb\n\t(version 20260101)\n\t(paper \"A3\")\n\t(layers)\n)\n";

#[test]
fn a_board_goes_on_the_paper_chosen() {
    let mut p = printing(true, &[("F.Cu", true), ("B.Cu", false), ("Edge.Cuts", true)]);
    let mut c = Choice { paper: 1, ..Choice::default() };
    let job = p.job(&c, saved(BOARD)).unwrap();
    assert_eq!(words(&job), "pcb export pdf --black-and-white --mode-single --layers F.Cu,Edge.Cuts --drill-shape-opt 1 --no-property-popups --scale 1.0000001");
    assert_eq!(copy(&job), BOARD.replace("\"A3\"", "\"USLetter\""));
    assert!((job.media, job.fit) == ("Letter", false));
    // A page for each layer, a scale of one's own, and turned.
    p.pick(Pick::All);
    c = Choice { one_each: true, mirror: true, colour: true, scale: Scale::Own, turn: Turn::Portrait, ..c };
    let job = p.job(&c, saved(BOARD)).unwrap();
    assert_eq!(words(&job), "pcb export pdf --mode-multipage --common-layers Edge.Cuts --layers F.Cu,B.Cu --drill-shape-opt 1 --no-property-popups --mirror --scale 2.5");
    assert!(copy(&job).contains("(paper \"USLetter\" portrait)"));
    for wrong in ["", "x", "0", "NaN", "101", "-1"] {
        p.own_scale = TextBox::line(wrong.into());
        assert!(p.job(&c, saved(BOARD)).is_err(), "{wrong}");
    }
    p.pick(Pick::None);
    assert!(p.job(&c, vec![]).unwrap_err().contains("layer"));
}
#[test]
fn the_drawing_sheet_keeps_the_page() {
    let p = printing(true, &[("F.Cu", true)]);
    let c = Choice { scale: Scale::Fit, frame: [true, true], ..Choice::default() };
    let job = p.job(&c, vec![]).unwrap();
    assert!(words(&job).ends_with("--include-border-title --scale 0"));
    assert!(job.copies.is_empty() && job.fit);
    // What is not saved is drawn from a copy, with its own page.
    assert_eq!(copy(&p.job(&c, saved(BOARD)).unwrap()), BOARD);
}
#[test]
fn only_the_sheets_chosen_are_printed() {
    let mut p = printing(false, &[("1", true), ("2", false), ("4", true)]);
    let c = Choice::default();
    let job = p.job(&c, vec![]).unwrap();
    assert_eq!(words(&job), "sch export pdf --black-and-white --exclude-pdf-property-popups --exclude-pdf-hierarchical-links --no-background-color --pages 1,4");
    p.pick(Pick::All);
    assert!(!words(&p.job(&c, vec![]).unwrap()).contains("--pages"));
    // One sheet has changes, so all of them are copied.
    let job = p.job(&c, vec![("/x/b.kicad_sch".into(), "new".into())]).unwrap();
    assert_eq!(job.copies, [("/x/a.kicad_sch".into(), None), ("/x/b.kicad_sch".into(), Some("new".to_owned()))]);
    assert!(p.job(&c, vec![("/y/c.kicad_sch".into(), String::new())]).is_err());
    // A page that others share, or without a number, cannot be told apart.
    for page in ["4", "", "a,b"] {
        let p = printing(false, &[(page, true), ("4", false)]);
        assert!(p.job(&c, vec![]).is_err(), "{page:?}");
    }
}
#[test]
fn colours_come_from_kicads_themes() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("colors")).unwrap();
    std::fs::write(dir.path().join("colors/mine.json"), r#"{"meta":{"name":"Mine"},"board":{"background":"rgb(1, 2, 3)"}}"#).unwrap();
    std::fs::write(dir.path().join("pcbnew.json"), r#"{"appearance":{"color_theme":"mine"}}"#).unwrap();
    let all = themes(Some(dir.path()));
    let told: Vec<_> = all.iter().map(|t| (t.key.as_str(), t.name.as_str(), t.ground.as_str())).collect();
    assert_eq!(told, [("", "As in KiCad", "rgb(1, 2, 3)"), ("_builtin_default", "KiCad Default", GROUND), ("_builtin_classic", "KiCad Classic", "rgb(0, 0, 0)"), ("mine", "Mine", "rgb(1, 2, 3)")]);
    assert_eq!(themes(None).len(), 3);
    let p = Printing { themes: all, ..printing(true, &[("F.Cu", true)]) };
    let c = Choice { colour: true, background: true, theme: "_builtin_classic".into(), ..Choice::default() };
    let said = words(&p.job(&c, saved(BOARD)).unwrap());
    assert!(said.contains("--theme _builtin_classic") && said.contains("--bg-color rgb(0, 0, 0)"), "{said}");
    // On white paper without colours.
    let said = words(&p.job(&Choice { colour: false, ..c }, saved(BOARD)).unwrap());
    assert!(!said.contains("--theme") && !said.contains("--bg-color"), "{said}");
}
#[test]
fn copies_lie_as_the_files_do() {
    let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for d in ["p/sub", "shared"] {
        std::fs::create_dir_all(from.path().join(d)).unwrap();
    }
    let at = |f: &str| from.path().join(f);
    std::fs::write(at("p/a.kicad_sch"), "a").unwrap();
    std::fs::write(at("shared/s.kicad_sch"), "s").unwrap();
    std::fs::write(at("p/frame.kicad_wks"), "w").unwrap();
    std::fs::write(at("p/a.kicad_pro"), r#"{"schematic":{"page_layout_descr_file":"frame.kicad_wks"}}"#).unwrap();
    let copies = [(at("p/a.kicad_sch"), None), (at("p/sub/b.kicad_sch"), Some("new".to_owned())), (at("p/../shared/s.kicad_sch"), None)];
    let top = copied(&copies, &at("p/a.kicad_sch"), to.path()).unwrap();
    let read = |f: &str| std::fs::read_to_string(top.with_file_name(f)).unwrap();
    assert_eq!([read("a.kicad_sch"), read("sub/b.kicad_sch"), read("../shared/s.kicad_sch"), read("frame.kicad_wks")], ["a", "new", "s", "w"]);
    assert!(top.with_extension("kicad_pro").is_file() && !at("p/sub/b.kicad_sch").exists());
    // Two names for one file, in either order: what is not saved is in both.
    let mut p = printing(false, &[("1", true)]);
    p.path = at("p/a.kicad_sch");
    p.files = vec![at("p/a.kicad_sch"), at("shared/s.kicad_sch"), at("p/../shared/s.kicad_sch")];
    for _ in 0..2 {
        let unsaved: Vec<_> = spelled(&p.files, &at("shared/s.kicad_sch")).into_iter().map(|f| (f, "newer".to_owned())).collect();
        assert_eq!(unsaved.len(), 2);
        let to = tempfile::tempdir().unwrap();
        let top = copied(&p.job(&Choice::default(), unsaved).unwrap().copies, &p.path, to.path()).unwrap();
        assert_eq!(std::fs::read_to_string(top.with_file_name("../shared/s.kicad_sch")).unwrap(), "newer");
        p.files.reverse();
    }
}
#[test]
fn a_page_is_put_in_where_there_is_none() {
    let text = "(kicad_pcb\n\t(version 1)\n)\n";
    let new = on_paper(text, "A4", true).unwrap();
    assert_eq!(sexpr::parse(&new).unwrap().get("paper").unwrap().compact(), "(paper \"A4\" portrait)");
    let user = on_paper("(kicad_pcb\n\t(paper \"User\" 100 200)\n\t(layers)\n)", "A4", false).unwrap();
    assert_eq!(user, "(kicad_pcb\n\t(paper \"A4\")\n\t(layers)\n)");
}
#[test]
fn printers_are_listed_with_the_usual_one_first() {
    assert_eq!(listed("a\nb accepting requests since today\nc\n", Some("b")), ["b", "a", "c"]);
    assert!(listed("", None).is_empty());
    let p = printing(false, &[("1", true)]);
    let c = Choice { copies: 3, ..Choice::default() };
    let args = send_args("P 1", &c, &p.job(&c, vec![]).unwrap(), "a.kicad_sch");
    assert_eq!(args.join("|"), "-d|P 1|-n|3|-t|a.kicad_sch|-o|media=A4|-o|fit-to-page|--");
}
/// KICAD_TEST_BOARD and KICAD_BLOOD_CLI. Nothing goes to a printer; KICAD_TEST_OUT keeps the pages.
#[test]
#[ignore = "draws the pages of a real board"]
fn prints_a_real_board_into_a_file() {
    let board = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let before = std::fs::read(&board).unwrap();
    let cli = find_blood_cli().unwrap();
    let out = std::env::var_os("KICAD_TEST_OUT").map(PathBuf::from);
    for (name, one_each, frame, scale, turn) in [("ground", false, false, Scale::Real, Turn::Auto), ("real", false, false, Scale::Real, Turn::Auto), ("each", true, false, Scale::Fit, Turn::Portrait), ("frame", false, true, Scale::Real, Turn::Auto)] {
        let mut p = printing(true, &[("F.Cu", true), ("B.Cu", true), ("Edge.Cuts", true)]);
        p.path = board.clone();
        let job = p.job(&Choice { one_each, frame: [true, frame], scale, turn, colour: name == "ground", background: true, ..Choice::default() }, vec![]).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let pdf = draw(&cli, &job, &board, dir.path()).unwrap();
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
        if let Some(out) = &out {
            std::fs::copy(&pdf, out.join(format!("{name}.pdf"))).unwrap();
        }
    }
    assert!(std::fs::read(&board).unwrap() == before);
}
/// KICAD_TEST_ROOT is a copy of KiCad's issue23403, whose two first sheets share a third one.
#[test]
#[ignore = "draws the pages of a real schematic with blood-kicad-cli"]
fn prints_sheets_that_are_not_saved() {
    let root = PathBuf::from(std::env::var_os("KICAD_TEST_ROOT").unwrap());
    let at = |f: &str| root.join(format!("{f}.kicad_sch"));
    let mut p = printing(false, &[("1", true), ("2", true), ("3", true), ("4", true)]);
    p.path = at("issue23403");
    p.files = ["issue23403", "top_level_sheet_1", "shared1"].map(at).to_vec();
    let was = std::fs::read_to_string(at("shared1")).unwrap();
    let new = was.trim_end().strip_suffix(')').unwrap().to_owned() + r#"(text "NOT SAVED YET" (exclude_from_sim no) (at 50 50 0) (effects (font (size 5 5))) (uuid "99999999-9999-4999-8999-999999999999")))"#;
    let c = Choice::default();
    let job = p.job(&c, vec![(at("shared1"), new)]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let pdf = draw(&find_blood_cli().unwrap(), &job, &p.path, dir.path()).unwrap();
    std::fs::copy(&pdf, PathBuf::from(std::env::var_os("KICAD_TEST_OUT").unwrap()).join("unsaved.pdf")).unwrap();
    assert!(std::fs::read_to_string(at("shared1")).unwrap() == was);
}
