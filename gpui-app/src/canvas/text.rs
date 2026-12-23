//! Newstroke, from KiCad common/newstroke_font.cpp. See assets/newstroke-license.txt
//! for the font licenses and scripts/newstroke.py for the reproducible packer.
const FONT: &[u8] = include_bytes!("../../assets/newstroke.bin");
const COUNT: usize = 65487;
const MISSING: &[u8] = b"F^K[KFYFY[K[";

fn glyph(c: char) -> &'static [u8] {
    let i = match c {
        '\u{ff01}'..='\u{ff5e}' => c as usize - 0xfee0,
        '\t' | '\u{a0}' | '\u{202f}' => 32,
        _ => c as usize,
    }
    .wrapping_sub(32);
    if i >= COUNT {
        return MISSING;
    }
    let offset = u32::from_le_bytes(FONT[i * 4..][..4].try_into().unwrap()) as usize;
    let data = &FONT[COUNT * 4 + offset..];
    let len = u16::from_le_bytes([data[0], data[1]]) as usize;
    match &data[2..2 + len] {
        b"RR" if !c.is_control() => MISSING,
        g => g,
    }
}

#[derive(Clone, Copy)]
pub(super) struct Run {
    pub scale: f64,
    pub y: f64,
    pub bar: Option<f64>,
}

impl Default for Run {
    fn default() -> Self {
        Self {
            scale: 1.,
            y: 0.,
            bar: None,
        }
    }
}

// Consume only balanced markup. Limit recursion on untrusted documents.
// Plain braces (including variable references) stay literal.
fn walk(
    mut s: &str,
    mut x: f64,
    run: Run,
    depth: u8,
    visit: &mut impl FnMut(f64, f64, Run, &[u8]),
) -> f64 {
    while let Some(c) = s.chars().next() {
        s = &s[c.len_utf8()..];
        if depth < 16 && matches!(c, '~' | '_' | '^') && s.starts_with('{') {
            let mut level = 0;
            if let Some(end) = s.char_indices().find_map(|(i, ch)| {
                match ch {
                    '{' => level += 1,
                    '}' => {
                        level -= 1;
                        if level == 0 {
                            return Some(i);
                        }
                    }
                    _ => (),
                }
                None
            }) {
                let mut child = run;
                if c == '~' {
                    child.bar = Some(run.y - 0.78 * run.scale);
                } else {
                    child.scale *= 0.7;
                    child.y += run.scale * if c == '_' { 0.45 } else { -0.45 };
                }
                x = walk(&s[1..end], x, child, depth + 1, visit);
                s = &s[end + 1..];
                continue;
            }
        }
        let g = glyph(c);
        let w = (g[1] as f64 - g[0] as f64) * run.scale / 21.;
        visit(x, w, run, g);
        x += w;
    }
    x
}

pub(super) fn layout(line: &str, mut visit: impl FnMut(f64, f64, Run, &[u8])) -> f64 {
    walk(line, 0., Run::default(), 0, &mut visit)
}

pub fn text_width(text: &str) -> f64 {
    text.lines()
        .map(|s| layout(s, |_, _, _, _| {}))
        .fold(0., f64::max)
}

#[test]
fn newstroke_metrics() {
    for code in 32..32 + COUNT {
        if let Some(c) = char::from_u32(code as u32) {
            let g = glyph(c);
            assert!(g.len() >= 2 && g.len() % 2 == 0, "{c}");
        }
    }
    for c in "embedded—reindustrialize POWER·PROFILER·REV A ±Ωµ°电源測試漢字かな".chars()
    {
        assert_ne!(glyph(c), glyph('?'), "{c}");
        assert_ne!(glyph(c), MISSING, "{c}");
        assert_ne!(glyph(c), b"RR", "{c}");
    }
    assert_eq!(glyph(' '), b"JZ");
    assert!(text_width("R101") > 3.);
}

#[test]
fn markup_and_metrics_agree() {
    assert_eq!(text_width("~{EN}"), text_width("EN"));
    assert_eq!(text_width("A\nEN"), text_width("EN"));
    let mut runs = Vec::new();
    let width = layout("~{V_{ISO}}^{2}", |_, _, run, _| runs.push(run));
    assert_eq!(runs.len(), 5);
    assert!(runs[0].bar.is_some() && runs[1].bar == runs[0].bar);
    assert!(runs[1].y > 0. && runs[4].y < 0. && runs[4].bar.is_none());
    assert!((width - text_width("V") - 0.7 * text_width("ISO2")).abs() < 1e-9);
    assert!(text_width("~{EN") > text_width("EN"));
}
