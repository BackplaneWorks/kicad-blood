//! Cached outline polygons are board coordinates. A field edit must never
//! leave an old glyph at its former location in a plot.
use super::*;

fn identity(n: &Sexpr) -> Option<String> {
    n.get("uuid")
        .or_else(|| n.get("tstamp"))
        .map(|id| id.arg(0))
}

fn container(n: &Sexpr) -> bool {
    matches!(
        n.key(),
        "footprint" | "module" | "dimension" | "table" | "table_cells" | "cells"
    )
}

fn cached(n: &Sexpr) -> bool {
    n.get("render_cache").is_some() || (container(n) && n.items().iter().any(cached))
}

fn invalidate(n: &mut Sexpr, old: Option<&Sexpr>) {
    if !cached(n) {
        return;
    }
    if n.get("render_cache").is_some() {
        // An untouched label may share its footprint with one that moved.
        // Ignore visibility and lock status, neither changes glyph positions.
        let affects = |v: &&Sexpr| !matches!(v.key(), "hide" | "locked");
        if !old.is_some_and(|prev| {
            prev.items()
                .iter()
                .filter(affects)
                .eq(n.items().iter().filter(affects))
        }) {
            n.items_mut().retain(|v| v.key() != "render_cache");
        }
    }
    if !container(n) {
        return;
    }
    let old = old.filter(|prev| {
        ["at", "transform", "layer"]
            .iter()
            .all(|k| prev.get(k) == n.get(k))
    });
    for (i, child) in n.items_mut().iter_mut().enumerate() {
        if !cached(child) {
            continue;
        }
        let previous = old.and_then(|prev| {
            let peer = prev.items().get(i);
            if let Some(id) = identity(child) {
                peer.filter(|v| identity(v).as_ref() == Some(&id))
                    .or_else(|| {
                        prev.items()
                            .iter()
                            .find(|v| identity(v).as_ref() == Some(&id))
                    })
            } else {
                peer
            }
        });
        invalidate(child, previous);
    }
}

pub(super) fn prepare(items: &mut [Sexpr], engine: &mut dyn Session) -> Result<(), String> {
    if !items.iter().any(cached) {
        return Ok(());
    }
    let board = sexpr::parse(&decode_snapshot(engine.render()?)?).map_err(|e| e.to_string())?;
    let originals: std::collections::HashMap<_, _> = board
        .items()
        .iter()
        .filter(|n| cached(n))
        .filter_map(|n| Some((identity(n)?, n)))
        .collect();
    for n in items.iter_mut().filter(|n| cached(n)) {
        let original = identity(n).and_then(|id| originals.get(&id).copied());
        invalidate(n, original);
    }
    Ok(())
}

#[test]
fn invalidate_only_the_changed_label() {
    let original = sexpr::parse(
        r#"(footprint "Demo"
        (fp_text user "A" (uuid "a") (render_cache "A" 0))
        (fp_text user "B" (uuid "b") (render_cache "B" 0)))"#,
    )
    .unwrap();
    let mut next = original.clone();
    next.get_mut("fp_text").unwrap().items_mut()[2] = sexpr::quote("C");
    invalidate(&mut next, Some(&original));
    assert_eq!(
        next.all("fp_text").map(cached).collect::<Vec<_>>(),
        [false, true]
    );
}

#[test]
#[ignore = "KICAD_TEST_BOARD points to tinytapeout-demo.kicad_pcb"]
fn outline_badge_rewrite() {
    let file = PathBuf::from(std::env::var_os("KICAD_TEST_BOARD").unwrap());
    let mut doc = Document::open(&file).unwrap();
    let before = doc.text().unwrap();
    let board = sexpr::parse(&before).unwrap();
    let fp = board
        .all("footprint")
        .find(|n| n.all("fp_text").any(|t| t.arg(1) == "ES0000??"))
        .unwrap();
    let count = before.matches("(render_cache ").count();
    for change in [
        "angle", "size", "face", "bold", "italic", "justify", "mirror", "content",
    ] {
        let mut part = fp.clone();
        let t = part
            .items_mut()
            .iter_mut()
            .find(|n| n.key() == "fp_text" && n.arg(1) == "ES0000??")
            .unwrap();
        assert!(cached(t));
        match change {
            "angle" => t.get_mut("at").unwrap().items_mut()[3] = sexpr::atom("45"),
            "content" => t.items_mut()[2] = sexpr::quote("New badge"),
            "justify" | "mirror" => t.get_mut("effects").unwrap().set(
                sexpr::parse(if change == "mirror" {
                    "(justify left bottom)"
                } else {
                    "(justify right bottom mirror)"
                })
                .unwrap(),
            ),
            _ => t.get_mut("effects").unwrap().get_mut("font").unwrap().set(
                sexpr::parse(match change {
                    "size" => "(size 1 2)",
                    "face" => r#"(face "Other")"#,
                    "bold" => "(bold yes)",
                    _ => "(italic yes)",
                })
                .unwrap(),
            ),
        }
        doc.rewrite("Badge text", &[part]).unwrap();
        let after = doc.text().unwrap();
        assert!(!after.contains("(render_cache \"ES0000??\""), "{change}");
        assert_eq!(
            after.matches("(render_cache ").count(),
            count - 1,
            "{change}"
        );
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before, "{change} undo");
    }
}
