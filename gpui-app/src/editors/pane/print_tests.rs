use super::*;
use crate::editors::sexpr;
use core::prelude::v1::test;

fn printing(board: bool, parts: &[(&str, bool)]) -> Printing {
    let parts = parts.iter().map(|(n, on)| (n.to_string(), format!("sheet {n}"), *on)).collect();
    Printing { board, path: "/x/a.kicad_pcb".into(), parts, shown: vec!["F.Cu".into()], copper: vec!["F.Cu".into(), "B.Cu".into()], wide: true, own_scale: TextBox::line("2,5".into()), printers: None, busy: false, note: String::new(), scroll: ScrollHandle::new() }
}
fn words(job: &Job) -> String {
    job.args.iter().map(|a| a.to_string_lossy()).collect::<Vec<_>>().join(" ")
}
const BOARD: &str = "(kicad_pcb\n\t(version 20260101)\n\t(paper \"A3\")\n\t(layers)\n)\n";

#[test]
fn a_board_goes_on_the_paper_chosen() {
    let mut p = printing(true, &[("F.Cu", true), ("B.Cu", false), ("Edge.Cuts", true)]);
    let mut c = Choice { paper: 1, ..Choice::default() };
    let job = p.job(&c, || Ok(Some(BOARD.into()))).unwrap();
    assert_eq!(words(&job), "pcb export pdf --black-and-white --mode-single --layers F.Cu,Edge.Cuts --drill-shape-opt 1 --no-property-popups --scale 1.0000001");
    assert_eq!(job.copy.unwrap(), BOARD.replace("\"A3\"", "\"USLetter\""));
    assert!((job.media, job.fit) == ("Letter", false));
    // A page for each layer, a scale of one's own, and turned.
    p.pick(Pick::All);
    c = Choice { one_each: true, mirror: true, colour: true, scale: Scale::Own, turn: Turn::Portrait, ..c };
    let job = p.job(&c, || Ok(Some(BOARD.into()))).unwrap();
    assert_eq!(words(&job), "pcb export pdf --mode-multipage --common-layers Edge.Cuts --layers F.Cu,B.Cu --drill-shape-opt 1 --no-property-popups --mirror --scale 2.5");
    assert!(job.copy.unwrap().contains("(paper \"USLetter\" portrait)"));
    for wrong in ["", "x", "0", "NaN", "101", "-1"] {
        p.own_scale = TextBox::line(wrong.into());
        assert!(p.job(&c, || Ok(Some(BOARD.into()))).is_err(), "{wrong}");
    }
    p.pick(Pick::None);
    assert!(p.job(&c, || Ok(None)).unwrap_err().contains("layer"));
}
#[test]
fn the_drawing_sheet_keeps_the_page_and_wants_a_saved_file() {
    let p = printing(true, &[("F.Cu", true)]);
    let c = Choice { scale: Scale::Fit, frame: [true, true], ..Choice::default() };
    let job = p.job(&c, || Ok(None)).unwrap();
    assert!(words(&job).ends_with("--include-border-title --scale 0"));
    assert!(job.copy.is_none() && job.fit);
    assert!(p.job(&c, || Ok(Some(BOARD.into()))).unwrap_err().starts_with("Save"));
}
#[test]
fn only_the_sheets_chosen_are_printed() {
    let mut p = printing(false, &[("1", true), ("2", false), ("4", true)]);
    let c = Choice::default();
    let job = p.job(&c, || Ok(None)).unwrap();
    assert_eq!(words(&job), "sch export pdf --black-and-white --exclude-pdf-property-popups --exclude-pdf-hierarchical-links --no-background-color --pages 1,4");
    p.pick(Pick::All);
    assert!(!words(&p.job(&c, || Ok(None)).unwrap()).contains("--pages"));
    assert!(p.job(&c, || Ok(Some(String::new()))).is_err());
    // A page that others share, or without a number, cannot be told apart.
    for page in ["4", "", "a,b"] {
        let p = printing(false, &[(page, true), ("4", false)]);
        assert!(p.job(&c, || Ok(None)).is_err(), "{page:?}");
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
    let args = send_args("P 1", &c, &p.job(&c, || Ok(None)).unwrap(), "a.kicad_sch");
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
    for (name, one_each, frame, scale, turn) in [("real", false, false, Scale::Real, Turn::Auto), ("each", true, false, Scale::Fit, Turn::Portrait), ("frame", false, true, Scale::Real, Turn::Auto)] {
        let mut p = printing(true, &[("F.Cu", true), ("B.Cu", true), ("Edge.Cuts", true)]);
        p.path = board.clone();
        let job = p.job(&Choice { one_each, frame: [true, frame], scale, turn, ..Choice::default() }, || Ok(None)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let pdf = draw(&cli, &job, &board, dir.path()).unwrap();
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));
        if let Some(out) = &out {
            std::fs::copy(&pdf, out.join(format!("{name}.pdf"))).unwrap();
        }
    }
    assert!(std::fs::read(&board).unwrap() == before);
}
