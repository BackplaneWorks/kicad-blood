//! Lossless S-expression tree for KiCad library files. Atoms keep their source spelling (quotes, `1.270`
//! versus `1.27`), so an edit changes only the tokens it touches. The writer lays text out the way KiCad's
//! own formatter does, so a file KiCad saved comes back byte for byte.
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Sexpr {
    /// A token as written, quotes included.
    Atom(String),
    List(Vec<Sexpr>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub offset: usize,
    pub message: &'static str,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}
impl std::error::Error for ParseError {}

/// Nested deeper than any KiCad file; stops a hostile file from overflowing the stack when the tree is dropped.
const MAX_DEPTH: usize = 256;

pub fn parse(src: &str) -> Result<Sexpr, ParseError> {
    let b = src.as_bytes();
    let fail = |offset, message| Err(ParseError { offset, message });
    let mut open: Vec<Vec<Sexpr>> = Vec::new();
    let mut root = None;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if root.is_some() {
            return fail(i, "text after the end of the file's list");
        }
        let node = match c {
            b'(' => {
                if open.len() == MAX_DEPTH {
                    return fail(i, "lists nested too deeply");
                }
                open.push(Vec::new());
                i += 1;
                continue;
            }
            b')' => {
                i += 1;
                match open.pop() {
                    Some(items) => Sexpr::List(items),
                    None => return fail(i - 1, "unexpected ')'"),
                }
            }
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                if i >= b.len() {
                    return fail(start, "unterminated string");
                }
                i += 1;
                Sexpr::Atom(src[start..i].to_string())
            }
            _ => {
                let start = i;
                while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'(' | b')' | b'"') {
                    i += 1;
                }
                Sexpr::Atom(src[start..i].to_string())
            }
        };
        match open.last_mut() {
            Some(parent) => parent.push(node),
            None if matches!(node, Sexpr::List(_)) => root = Some(node),
            None => return fail(i, "expected '('"),
        }
    }
    if !open.is_empty() {
        return fail(b.len(), "unexpected end of file, a list is still open");
    }
    root.ok_or(ParseError { offset: 0, message: "empty file" })
}

pub fn quote(text: &str) -> Sexpr {
    let mut s = String::with_capacity(text.len() + 2);
    s.push('"');
    for c in text.chars() {
        match c {
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            c => s.push(c),
        }
    }
    s.push('"');
    Sexpr::Atom(s)
}

/// Millimetres (or degrees) as KiCad prints them: at most six decimals, no trailing zeros, never `-0`.
pub fn num(v: f64) -> Sexpr {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    Sexpr::Atom(if s == "-0" { "0".into() } else { s.into() })
}

pub fn atom(s: &str) -> Sexpr {
    Sexpr::Atom(s.into())
}

/// `(key item item ...)`
pub fn list(key: &str, items: impl IntoIterator<Item = Sexpr>) -> Sexpr {
    Sexpr::List(std::iter::once(atom(key)).chain(items).collect())
}

impl Sexpr {
    pub fn items(&self) -> &[Sexpr] {
        match self {
            Sexpr::List(v) => v,
            Sexpr::Atom(_) => &[],
        }
    }

    /// Panics on an atom: callers hold a node they matched by `key`, which only a list has.
    pub fn items_mut(&mut self) -> &mut Vec<Sexpr> {
        match self {
            Sexpr::List(v) => v,
            Sexpr::Atom(a) => panic!("{a} is not a list"),
        }
    }

    /// The list's leading keyword, "" for an atom.
    pub fn key(&self) -> &str {
        match self.items().first() {
            Some(Sexpr::Atom(a)) => a,
            _ => "",
        }
    }

    /// The token's text with quoting undone; "" for a list.
    pub fn text(&self) -> String {
        let Sexpr::Atom(a) = self else { return String::new() };
        let Some(inner) = a.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else { return a.clone() };
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match (c, if c == '\\' { chars.next() } else { None }) {
                ('\\', Some('n')) => out.push('\n'),
                ('\\', Some('r')) => out.push('\r'),
                ('\\', Some('t')) => out.push('\t'),
                ('\\', Some(e)) => out.push(e),
                (c, _) => out.push(c),
            }
        }
        out
    }

    pub fn arg(&self, i: usize) -> String {
        self.items().get(i + 1).map(Sexpr::text).unwrap_or_default()
    }

    pub fn num(&self, i: usize) -> Option<f64> {
        match self.items().get(i + 1)? {
            Sexpr::Atom(a) => a.parse().ok().filter(|v: &f64| v.is_finite()),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Sexpr> {
        self.items().iter().find(|n| n.key() == key)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Sexpr> {
        match self {
            Sexpr::List(v) => v.iter_mut().find(|n| n.key() == key),
            _ => None,
        }
    }

    pub fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a Sexpr> + 'a {
        self.items().iter().filter(move |n| n.key() == key)
    }

    /// Follow `path` down through child lists.
    pub fn at(&self, path: &[&str]) -> Option<&Sexpr> {
        path.iter().try_fold(self, |n, k| n.get(k))
    }

    pub fn xy(&self, key: &str) -> Option<[f64; 2]> {
        let n = self.get(key)?;
        Some([n.num(0)?, n.num(1)?])
    }

    /// Replace the child list with the same keyword, or append it.
    pub fn set(&mut self, node: Sexpr) {
        match self.get_mut(&node.key().to_string()) {
            Some(old) => *old = node,
            None => self.items_mut().push(node),
        }
    }

    /// True for a bare flag, `(key yes)` or `(key)`. `(key no)` is false.
    pub fn flag(&self, key: &str) -> bool {
        self.items().iter().any(|n| match n {
            Sexpr::Atom(a) => a == key,
            n => n.key() == key && n.items().get(1).is_none_or(|v| v.text() == "yes"),
        })
    }

    fn write(&self, out: &mut String) {
        match self {
            Sexpr::Atom(a) => out.push_str(a),
            Sexpr::List(v) => {
                out.push('(');
                for (i, n) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(' ');
                    }
                    n.write(out);
                }
                out.push(')');
            }
        }
    }

    /// The whole tree on one line, as it goes on the clipboard's comparison side and into tests.
    pub fn compact(&self) -> String {
        let mut s = String::new();
        self.write(&mut s);
        s
    }

    /// File text in KiCad's layout (`KICAD_FORMAT::Prettify`, normal mode).
    pub fn to_file(&self) -> String {
        prettify(&self.compact())
    }
}

/// One `(xy ...)` run may share a line up to this column.
const XY_COLUMN_LIMIT: usize = 99;
/// Past this column a list's further plain tokens go one per line (image data, group members).
const TOKEN_WRAP_COLUMN: usize = 72;

fn prettify(src: &str) -> String {
    fn newline(out: &mut Vec<u8>, depth: usize) {
        out.push(b'\n');
        out.resize(out.len() + depth, b'\t');
    }
    let b = src.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len() * 5 / 4);
    let (mut depth, mut column, mut last, mut slashes) = (0usize, 0usize, 0u8, 0usize);
    let (mut quoted, mut in_xy, mut multiline, mut spaced) = (false, false, false, false);
    for i in 0..b.len() {
        let c = b[i];
        if c == b' ' && !quoted {
            let next = b[i + 1..].iter().copied().find(|c| *c != b' ').unwrap_or(0);
            if !spaced && depth > 0 && last != b'(' && next != b')' && next != b'(' {
                if in_xy || column < TOKEN_WRAP_COLUMN {
                    out.push(b' ');
                    column += 1;
                } else {
                    newline(&mut out, depth);
                    column = depth;
                    multiline = true;
                }
                spaced = true;
            }
            continue;
        }
        spaced = false;
        match c {
            b'(' if !quoted => {
                let xy = b[i + 1..].starts_with(b"xy ");
                if out.is_empty() {
                    out.push(b'(');
                    column += 1;
                } else if in_xy && xy && column < XY_COLUMN_LIMIT {
                    out.extend_from_slice(b" (");
                    column += 2;
                } else {
                    newline(&mut out, depth);
                    out.push(b'(');
                    column = depth + 1;
                }
                in_xy = xy;
                depth += 1;
            }
            b')' if !quoted => {
                depth -= 1;
                if last == b')' || multiline {
                    newline(&mut out, depth);
                    column = depth;
                    multiline = false;
                }
                out.push(b')');
                column += 1;
            }
            _ => {
                if c == b'\\' {
                    slashes += 1;
                } else {
                    if c == b'"' && slashes % 2 == 0 {
                        quoted = !quoted;
                    }
                    slashes = 0;
                }
                out.push(c);
                column += 1;
            }
        }
        last = c;
    }
    out.push(b'\n');
    // Only ASCII was inserted, between whole tokens.
    String::from_utf8(out).expect("prettify keeps UTF-8 intact")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn atoms_keep_their_spelling_and_text_unescapes() {
        let src = r#"(a "q\"\\\n" 1.270 (b) %R ${X})"#;
        let t = parse(src).unwrap();
        assert_eq!(t.compact(), src);
        assert_eq!(t.arg(0), "q\"\\\n");
        assert_eq!(quote(&t.arg(0)), t.items()[1]);
    }

    #[test]
    fn numbers_match_kicad() {
        for (v, s) in [(1.27, "1.27"), (-0.0000001, "0"), (100.0, "100"), (0.0, "0"), (-2.54, "-2.54")] {
            assert_eq!(num(v), atom(s));
        }
    }

    #[test]
    fn damaged_input_is_an_error_not_a_panic() {
        for s in ["", "(", ")", "a", "(a))", "(a \"b", "(a \"b\\", "(a) (b)"] {
            assert!(parse(s).is_err(), "{s:?}");
        }
        assert!(parse(&"(".repeat(100_000)).is_err());
    }

    /// Every library KiCad ships must survive open and save: byte for byte when KiCad wrote it, and with the
    /// same tree when the footprint generator did (it breaks `xy` lines its own way). KICAD_SHARE is a share/kicad folder.
    #[test]
    #[ignore = "needs an installed KiCad 10 library, set KICAD_SHARE"]
    fn stock_libraries_round_trip() {
        fn walk(dir: &Path, ok: &mut usize, relaid: &mut usize, bad: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, ok, relaid, bad);
                } else if matches!(p.extension().and_then(|e| e.to_str()), Some("kicad_sym" | "kicad_mod")) {
                    let src = std::fs::read_to_string(&p).unwrap();
                    match parse(&src) {
                        Ok(t) if t.to_file() == src => *ok += 1,
                        Ok(t) if t.get("generator").is_some_and(|g| g.arg(0) == "kicad-footprint-generator")
                            && parse(&t.to_file()).as_ref() == Ok(&t) => *relaid += 1,
                        r => bad.push(format!("{} parsed {}", p.display(), r.is_ok())),
                    }
                }
            }
        }
        let root = std::env::var("KICAD_SHARE").expect("KICAD_SHARE");
        let (mut ok, mut relaid, mut bad) = (0, 0, vec![]);
        walk(&Path::new(&root).join("symbols"), &mut ok, &mut relaid, &mut bad);
        walk(&Path::new(&root).join("footprints"), &mut ok, &mut relaid, &mut bad);
        eprintln!("{ok} identical, {relaid} generator files relaid, {} differ", bad.len());
        assert!(ok > 0 && bad.is_empty(), "{:#?}", &bad[..bad.len().min(20)]);
    }
}
