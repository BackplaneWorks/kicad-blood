//! What a text on a board looks like, setting by setting, as KiCad's properties panel has it: texts, text
//! boxes, and the texts and fields of a footprint, which come here as texts of the board with a mark.
use super::super::*;
use super::super::board_edits::{length, yes};
use crate::editors::sexpr::{Sexpr, atom, list, num};
use crate::editors::text_style::{self, About, BOLDER, Manner, PLAIN_PEN, Style};

/// Says of a text that lies on the board for now what it is in its footprint.
const OWNED: &str = "of_a_part";
const ACROSS: [&str; 3] = ["left", "centre", "right"];
const ALONG: [&str; 3] = ["top", "centre", "bottom"];
/// KiCad's limits for the size of a letter, in mm.
const SIZES: std::ops::RangeInclusive<f64> = 0.001..=250.;
const PLAIN: &str = "KiCad Font";

pub(in super::super) fn own(n: &mut Sexpr, was: &str) {
    n.items_mut().push(list(OWNED, [atom(was)]));
}
pub(in super::super) fn disown(n: &mut Sexpr) {
    n.items_mut().retain(|c| c.key() != OWNED);
}
fn owner(n: &Sexpr) -> Option<String> {
    n.get(OWNED).map(|o| o.arg(0))
}
fn is(n: &Sexpr) -> bool {
    matches!(n.key(), "gr_text" | "gr_text_box") && n.get("effects").is_some()
}
fn yes_no(on: bool) -> String {
    if on { "yes" } else { "no" }.into()
}

pub(super) fn choices(key: &str) -> Vec<String> {
    let of = |all: &[&str]| all.iter().map(|w| w.to_string()).collect();
    match key {
        "Bold" | "Italic" | "Mirrored" | "Auto thickness" | "Visible" | "Keep upright" => of(&["yes", "no"]),
        "Aligned across" => of(&ACROSS),
        "Aligned along" => of(&ALONG),
        "Font" => std::iter::once(PLAIN.to_owned()).chain(drawing_import::svg::font_names()).collect(),
        _ => vec![],
    }
}
/// All but its words, its place and its layer.
pub(in super::super) fn properties(n: &Sexpr, version: i64) -> Vec<(String, String)> {
    if !is(n) {
        return vec![];
    }
    let font = n.at(&["effects", "font"]);
    let on = |key: &str| font.is_some_and(|f| f.flag(key));
    let [h, w] = font.and_then(|f| f.xy("size")).unwrap_or([1.524; 2]);
    let face = font.and_then(|f| f.get("face")).map(|f| f.arg(0)).filter(|f| !f.is_empty());
    let own = font.and_then(|f| f.get("thickness")).and_then(|t| t.num(0)).filter(|t| *t > 0.);
    let baked = on("bold") && face.is_none() && (version as f64) < PLAIN_PEN;
    // By itself it goes by the width of the letters, and is never wider than a quarter of them.
    let pen = own.map_or((w / if on("bold") { 5. } else { 8. }).min(w.min(h) / 4.), |t| if baked { t / BOLDER } else { t });
    let just = n.at(&["effects", "justify"]);
    let side = |all: [&str; 3]| [0, 2].map(|i| all[i]).into_iter().find(|s| just.is_some_and(|j| j.flag(s))).unwrap_or("centre").to_owned();
    let mm = |v: f64| num((v * 1e6).round() / 1e6).text();
    let mut out = vec![
        ("Font", face.unwrap_or(PLAIN.into())),
        ("Text width", mm(w)),
        ("Text height", mm(h)),
        ("Auto thickness", yes_no(own.is_none())),
        ("Thickness", mm(pen)),
        ("Bold", yes_no(on("bold"))),
        ("Italic", yes_no(on("italic"))),
        ("Mirrored", yes_no(just.is_some_and(|j| j.flag("mirror")))),
        ("Aligned across", side(ACROSS)),
        ("Aligned along", side(ALONG)),
    ];
    // A text box has it among its own.
    if n.key() == "gr_text" {
        out.push(("Knockout", yes_no(n.get("layer").is_some_and(|l| l.flag("knockout")))));
    }
    if let Some(was) = owner(n) {
        if was == "property" {
            out.push(("Visible", yes_no(!text_style::is_hidden(n))));
        }
        out.push(("Keep upright", yes_no(!text_style::is_free(n))));
    }
    out.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}
/// Sets one of these. False when it is none of them.
pub(in super::super) fn set(n: &mut Sexpr, key: &str, value: &str, version: i64) -> R<bool> {
    let Some((_, now)) = properties(n, version).into_iter().find(|p| p.0 == key) else { return Ok(false) };
    let value = value.trim();
    let size = || length(value).and_then(|v| if SIZES.contains(&v) { Ok(Some(v)) } else { Err(format!("{key} goes from 0.001 to 250 mm")) });
    let side = |all: [&'static str; 3]| {
        let word = if value.eq_ignore_ascii_case("center") { "centre" } else { value };
        all.into_iter().find(|w| w.eq_ignore_ascii_case(word)).map(Some).ok_or_else(|| format!("{key} is one of: {}", all.join(", ")))
    };
    let mut style = Style::default();
    match key {
        "Font" if value.is_empty() => return Err("Name a font".into()),
        "Font" => style.font = Some(value.into()),
        "Text width" => style.width = size()?,
        "Text height" => style.height = size()?,
        "Auto thickness" => {
            let on = yes(value)?;
            if on == (now == "yes") {
                return Ok(true);
            }
            // As in KiCad it starts from what the letters have without bold.
            let w = n.at(&["effects", "font"]).and_then(|f| f.xy("size")).map_or(1.524, |s| s[1]);
            style.pen = Some(if on { 0. } else { w / 8. });
        }
        "Thickness" => match length(value)? {
            v if (0. ..=250.).contains(&v) => style.pen = Some(v),
            _ => return Err("Thickness goes from 0 (by the size) to 250 mm".into()),
        },
        "Bold" => style.bold = Some(yes(value)?),
        "Italic" => style.italic = Some(yes(value)?),
        "Mirrored" => style.mirror = Some(yes(value)?),
        "Aligned across" => style.across = side(ACROSS)?,
        "Aligned along" => style.along = side(ALONG)?,
        "Knockout" => style.knockout = Some(yes(value)?),
        "Visible" => text_style::show(n, yes(value)?, true),
        "Keep upright" => text_style::stand(n, yes(value)?),
        _ => return Ok(false),
    }
    let manner = Manner { board: true, wide: (version as f64) < PLAIN_PEN, outside: true };
    style.write(&About::default(), n, manner);
    Ok(true)
}

#[cfg(test)]
#[path = "board_words_tests.rs"]
mod tests;
