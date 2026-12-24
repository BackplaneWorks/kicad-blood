use super::*;
use crate::editors::sexpr::parse;

#[test]
fn an_old_module_reads_like_a_new_footprint() {
    let old = parse(
        r#"(module lib:SO-2 (layer F.Cu) (tedit 5DC5F6A4) (attr smd) (fp_text reference REF** (at 0 -8.8) (layer F.SilkS) hide)
            (fp_text user %R (at 0 0) (layer F.Fab)) (property "LCSC Part" "C1")
            (fp_arc (start -5.2 0) (end -5.2 -0.76) (angle 180) (layer F.SilkS) (width 0.25))
            (pad 1 smd oval (at 1 0) (size 1 2) (layers F.Cu F.Mask)) (model x.wrl (at (xyz 1 0 0))))"#,
    )
    .unwrap();
    let new = modern(&old);
    assert_eq!((new.key(), new.arg(0)), ("footprint", "lib:SO-2".into()));
    let reference = new.all("property").next().unwrap();
    assert_eq!((reference.arg(0), reference.arg(1), reference.flag("hide")), ("Reference".into(), "REF**".into(), true));
    assert_eq!(new.get("fp_text").unwrap().arg(1), "${REFERENCE}");
    let arc = new.get("fp_arc").unwrap();
    let near = |key: &str, [x, y]: XY| arc.xy(key).is_some_and(|p| (p[0] - x).hypot(p[1] - y) < 1e-6);
    assert!(near("start", [-5.2, -0.76]) && near("mid", [-4.44, 0.]) && near("end", [-5.2, 0.76]), "{}", arc.compact());
    assert_eq!(new.get("pad").unwrap().items()[1].compact(), "\"1\"");
    assert_eq!(new.at(&["model", "offset", "xyz"]).and_then(|p| p.num(0)), Some(25.4));
}

/// KICAD_OLD holds old footprints, KICAD_NEW the same files after `kicad-cli fp upgrade`.
#[test]
#[ignore = "requires KICAD_OLD and KICAD_NEW"]
fn old_modules_match_kicads_upgrade() {
    let dir = |v: &str| PathBuf::from(std::env::var_os(v).unwrap());
    let (mut same, mut all) = (0, 0);
    for file in fs::read_dir(dir("KICAD_OLD")).unwrap().map(|f| f.unwrap()) {
        let read = |p: PathBuf| parse(&fs::read_to_string(p).unwrap()).unwrap();
        let ours = modern(&read(file.path()));
        let theirs = read(dir("KICAD_NEW").join(file.file_name()));
        let theirs = theirs.get("footprint").unwrap_or(&theirs);
        all += 1;
        match change_footprint::unlike(&ours, theirs) {
            None => same += 1,
            Some(why) => println!("edits: {} {why}", file.file_name().to_string_lossy()),
        }
    }
    println!("note: {same} of {all} as KiCad reads them");
    assert_eq!(same, all);
}
