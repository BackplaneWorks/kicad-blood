//! `${NAME}` in the texts of boards and sheets: what the engine leaves, which is all but the
//! fields of the text's own part, in KiCad's order: other parts, the file, the title block, the
//! project's own variables.
use super::*;
use crate::editors::sexpr::Sexpr;
use serde_json::Value;
use std::collections::HashMap;

/// KiCad goes this deep too.
const DEEPEST: usize = 10;

/// `text` with each name `find` knows replaced, inner ones first. The others stay as they are.
pub(crate) fn expand(text: &str, find: &dyn Fn(&str) -> Option<String>) -> String {
    fn once(text: &str, find: &dyn Fn(&str) -> Option<String>, deep: usize) -> (String, bool) {
        let (mut out, mut rest, mut found) = (String::new(), text, false);
        while let Some(i) = rest.find("${") {
            // With a backslash before it, it is meant as it stands.
            let plain = rest[..i].ends_with('\\');
            let mut open = 0;
            let end = rest[i..].char_indices().find_map(|(k, c)| {
                match c {
                    '{' => open += 1,
                    '}' => open -= 1,
                    _ => {}
                }
                (c == '}' && open == 0).then_some(i + k)
            });
            let Some(end) = end else { break };
            out.push_str(&rest[..i]);
            let token = &rest[i + 2..end];
            let token = if !plain && token.contains("${") && deep < DEEPEST { once(token, find, deep + 1).0 } else { token.to_owned() };
            match find(&token).filter(|_| !plain) {
                // These are for the checks alone.
                _ if !plain && ["ERC_WARNING", "ERC_ERROR", "DRC_WARNING", "DRC_ERROR"].iter().any(|k| token.starts_with(k)) => found = true,
                Some(value) => {
                    out.push_str(&value);
                    found = true;
                }
                None => out.push_str(&format!("${{{token}}}")),
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        (out, found)
    }
    let mut now = text.to_owned();
    for _ in 0..DEEPEST {
        let (next, found) = once(&now, find, 0);
        now = next;
        if !found || !now.contains("${") {
            break;
        }
    }
    now.replace("\\${", "${")
}

/// A text of a file with `{slash}` and the like written out. `${}`, `~{}`, `^{}` and `_{}` stay.
pub(crate) fn plain(text: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let mut open = 0;
        let end = rest[i..].char_indices().find_map(|(k, c)| {
            open += i32::from(c == '{') - i32::from(c == '}');
            (open == 0).then_some(i + k)
        });
        let Some(end) = end else {
            out.push('{');
            rest = &rest[i + 1..];
            continue;
        };
        let token = &rest[i + 1..end];
        let known = match token {
            _ if rest[..i].ends_with(['$', '@', '~', '^', '_']) => None,
            "dblquote" => Some("\""),
            "quote" => Some("'"),
            "lt" => Some("<"),
            "gt" => Some(">"),
            "backslash" => Some("\\"),
            "slash" => Some("/"),
            "bar" => Some("|"),
            "comma" => Some(","),
            "colon" => Some(":"),
            "space" => Some(" "),
            "dollar" => Some("$"),
            "tab" => Some("\t"),
            "return" => Some("\n"),
            "brace" => Some("{"),
            _ => None,
        };
        match known {
            Some(c) => out.push_str(c),
            None => out.push_str(&format!("{{{}}}", plain(token))),
        }
        rest = &rest[end + 1..];
    }
    out + rest
}

/// Where a copy of a sheet is in its schematic, as its texts can say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub page: String,
    pub count: String,
    pub name: String,
    /// `/` for the top sheet, else the names down to this one: `/Power/Input/`.
    pub path: String,
    pub file: String,
    pub projectless: bool,
    pub project_file: Option<PathBuf>,
    /// The sheets drawn on it: id, page, name and file.
    pub inner: Vec<(String, String, String, String)>,
}
impl Place {
    /// What `name` says here, or for a text of the sheet symbol `inner`.
    pub(crate) fn says(&self, name: &str, inner: Option<&str>) -> Option<String> {
        let inner = match inner {
            Some(id) => Some(self.inner.iter().find(|i| i.0 == id)?),
            None => None,
        };
        Some(match name {
            "#" => inner.map_or(&self.page, |i| &i.1).clone(),
            "##" => self.count.clone(),
            "SHEETFILE" => inner.map_or(&self.file, |i| &i.3).clone(),
            "SHEETNAME" => inner.map_or(&self.name, |i| &i.2).clone(),
            "SHEETPATH" => inner.map_or(self.path.clone(), |i| format!("{}{}/", self.path, i.2)),
            _ => return None,
        })
    }
}

/// What the names mean in one file.
#[derive(Default)]
pub(super) struct Vars {
    names: HashMap<String, String>,
    /// The parts by their id, listed when a text first asks for one.
    parts: std::cell::OnceCell<HashMap<String, u32>>,
}

/// Unix seconds and seconds east of UTC at the same instant.
fn clock() -> (i64, i64) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    #[cfg(unix)]
    let offset = {
        let mut local = unsafe { std::mem::zeroed::<libc::tm>() };
        let seconds = now as libc::time_t;
        let known = unsafe { !libc::localtime_r(&seconds, &mut local).is_null() };
        if known { local.tm_gmtoff as i64 } else { 0 }
    };
    #[cfg(windows)]
    let offset = {
        use windows_sys::Win32::{Foundation::FILETIME, Storage::FileSystem::FileTimeToLocalFileTime};
        // FILETIME counts 100 ns intervals since 1601-01-01.
        let ticks = (now + 11_644_473_600) * 10_000_000;
        let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        let mut local = utc;
        if unsafe { FileTimeToLocalFileTime(&utc, &mut local) } != 0 {
            let here = (i64::from(local.dwHighDateTime) << 32) | i64::from(local.dwLowDateTime);
            (here - ticks) / 10_000_000
        } else { 0 }
    };
    #[cfg(not(any(unix, windows)))]
    let offset = 0;
    (now, offset)
}

fn local_time() -> i64 {
    let (now, offset) = clock();
    now + offset
}

/// Evaluate only the displayed string, after resolving sheet and part variables.
/// Older libraries and unsupported expressions leave the source readable.
pub(crate) fn evaluate(text: String, path: &Path) -> String {
    if !text.contains("@{") {
        return text;
    }
    let (now, offset) = clock();
    let path = crate::engine::agents::strip_verbatim_prefix(path.to_owned());
    let request = serde_json::json!({"text": text, "path": path.to_string_lossy(), "now": now, "offset": offset});
    match dispatch("EvaluateText", &request) {
        Ok(reply) => reply["text"].as_str().map(str::to_owned).unwrap_or(text),
        Err(_) => text,
    }
}
/// Now, as in `Thu Dec 24 08:17:46 2026`.
pub(super) fn now() -> String {
    let now = local_time();
    let (day, s) = (now.div_euclid(86400), now.rem_euclid(86400));
    let [y, m, d] = date(day);
    let week = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize];
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][m as usize - 1];
    format!("{week} {month} {d:>2} {:02}:{:02}:{:02} {y}", s / 3600, s / 60 % 60, s % 60)
}
/// Local timestamp for KiCad JSON reports.
pub(super) fn iso_now() -> String {
    let now = local_time();
    let [y, m, d] = date(now.div_euclid(86400));
    let s = now.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}
/// Today where the computer is, as KiCad writes it.
fn today() -> String {
    let [y, m, d] = date(local_time().div_euclid(86400));
    format!("{y:04}-{m:02}-{d:02}")
}
/// Year, month and day of a day counted from 1970.
fn date(day: i64) -> [i64; 3] {
    // Years counted from March, so that a leap day comes last.
    let z = day + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1]
}

/// What a project calls its own. Any value counts by its text.
pub(crate) fn of_project(project: &Value) -> Vec<(String, String)> {
    let mut all: Vec<_> = project["text_variables"].as_object().into_iter().flatten()
        .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect();
    all.sort();
    all
}

/// What `name` of a part says.
pub(crate) fn of_part(n: &Sexpr, reference: Option<String>, name: &str) -> Option<String> {
    let property = |name: &str| n.all("property").find(|p| p.arg(0).eq_ignore_ascii_case(name)).map(|p| p.arg(1));
    // Boards before KiCad 8 have these two as texts.
    let old = |name: &str| n.all("fp_text").find(|t| t.arg(0) == name).map(|t| t.arg(1));
    let library = n.items().get(1).filter(|_| n.key() == "footprint").map(|_| n.arg(0));
    // A pad or a pin named in brackets.
    if let Some((what, pad)) = name.strip_suffix(')').and_then(|t| t.split_once('(')) {
        let pad = n.all("pad").find(|p| p.arg(0) == pad)?;
        let net = || pad.get("net").map(|t| if t.items().len() > 2 { t.arg(1) } else { t.arg(0) }).unwrap_or_default();
        return match what {
            "NET_NAME" => Some(net()),
            "SHORT_NET_NAME" => Some(net().rsplit('/').next().unwrap_or_default().to_owned()),
            "PIN_NAME" => Some(pad.get("pinfunction").map(|f| f.arg(0)).unwrap_or_default()),
            _ => None,
        };
    }
    match name {
        "REFERENCE" => reference.or_else(|| property("Reference")).or_else(|| old("reference")),
        "VALUE" => property("Value").or_else(|| old("value")),
        "LAYER" => n.get("layer").map(|l| l.arg(0)),
        "FOOTPRINT_LIBRARY" => library.map(|l| l.split_once(':').map_or(String::new(), |l| l.0.to_owned())),
        "FOOTPRINT_NAME" => library.map(|l| l.split_once(':').map_or(l.clone(), |l| l.1.to_owned())),
        _ => property(name),
    }
}

fn assembly_vars(names: &mut HashMap<String, String>, schematic: bool, config: &Value, variant: &str) {
    let description = config["schematic"]["variants"].as_array().into_iter().flatten()
        .find(|v| !variant.is_empty() && v["name"] == variant)
        .and_then(|v| v["description"].as_str()).unwrap_or_default();
    names.insert("VARIANT".into(), variant.into());
    names.insert("VARIANT_DESC".into(), description.into());
    if schematic {
        names.insert("VARIANTNAME".into(), variant.into());
    }
}

impl Doc {
    pub(super) fn layer_name(&self, id: i32) -> &str {
        self.layers.iter().find(|l| l.id == id).map_or("", |l| l.name.as_str())
    }
    pub(super) fn project_file(&self) -> PathBuf {
        if let Some((_, file)) = &self.assembly {
            return file.clone();
        }
        if let Some(file) = &self.place.project_file {
            return file.clone();
        }
        let project = self.copy().0;
        self.folder.join(format!("{project}.kicad_pro"))
    }
    pub(super) fn vars(&self) -> Vars {
        let mut names: HashMap<String, String> = HashMap::new();
        let project = self.copy().0.to_owned();
        let variant = self.assembly.as_ref().map_or("", |(name, _)| name.as_str());
        let file = self.project_file();
        let config: Value = fs::read(&file).ok().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default();
        names.extend(of_project(&config));
        assembly_vars(&mut names, self.kind == KB_DOC_SCHEMATIC, &config, variant);
        names.insert("PROJECTNAME".into(), project.clone());
        names.insert("CURRENT_DATE".into(), today());
        // An empty title block says that they are empty, not that they are unknown.
        for name in ["TITLE", "ISSUE_DATE", "REVISION", "COMPANY"].map(str::to_owned).into_iter().chain((1..=9).map(|i| format!("COMMENT{i}"))) {
            names.insert(name, String::new());
        }
        if let Ok(block) = self.section("title_block") {
            for (key, name) in [("title", "TITLE"), ("date", "ISSUE_DATE"), ("rev", "REVISION"), ("company", "COMPANY")] {
                if let Some(n) = block.get(key) {
                    names.insert(name.into(), n.arg(0));
                }
            }
            names.extend(block.all("comment").map(|c| (format!("COMMENT{}", c.arg(0)), c.arg(1))));
        }
        // The project here is the file's own name, also of a sheet in another project.
        let path = self.folder.join(format!("{}.{}", self.project, if self.kind == KB_DOC_BOARD { "kicad_pcb" } else { "kicad_sch" }));
        names.insert("FILENAME".into(), path.file_name().unwrap_or_default().to_string_lossy().into_owned());
        names.insert("FILEPATH".into(), path.display().to_string());
        Vars { names, parts: Default::default() }
    }
    fn parts_by_id(&self) -> HashMap<String, u32> {
        let parts = self.items.iter().enumerate().filter(|(_, t)| matches!(t.kind, KB_ITEM_FOOTPRINT | KB_ITEM_SYMBOL));
        parts.map(|(i, t)| (uuid_text(t.uuid_hi, t.uuid_lo), i as u32)).collect()
    }

    /// The sheet symbol that an item is or belongs to.
    pub(super) fn sheet_symbol(&self, item: u32) -> Option<String> {
        let t = self.items[item as usize];
        let up = if t.kind == KB_ITEM_SHEET { t } else { *self.items.get(t.parent as usize)? };
        (up.kind == KB_ITEM_SHEET).then(|| uuid_text(up.uuid_hi, up.uuid_lo))
    }
    /// A text as it is shown. `layer` is the board's layer it is on, `sheet` the sheet symbol.
    pub(super) fn spelled(&self, text: &str, layer: &str, sheet: Option<&str>, vars: &std::cell::OnceCell<Vars>) -> String {
        let expanded = expand(text, &|name| {
            if name == "LAYER" && self.kind == KB_DOC_BOARD {
                return Some(layer.to_owned());
            }
            if self.kind == KB_DOC_SCHEMATIC && name == "PROJECTNAME" {
                self.placed.set(true);
                if self.place.projectless {
                    return Some(String::new());
                }
            }
            if self.kind == KB_DOC_SCHEMATIC && matches!(name, "#" | "##" | "SHEETNAME" | "SHEETPATH" | "SHEETFILE") {
                self.placed.set(true);
                return self.place.says(name, sheet);
            }
            let vars = vars.get_or_init(|| self.vars());
            let Some((part, field)) = name.split_once(':') else { return vars.names.get(name).cloned() };
            let of = |i: u32| {
                let n = self.expression(self.items[i as usize]).ok()?;
                let reference = self.reference(&n).or_else(|| n.all("property").find(|p| p.arg(0) == "Reference").map(|p| p.arg(1)));
                Some((n, reference))
            };
            let parts = vars.parts.get_or_init(|| self.parts_by_id());
            let found = match parts.get(&part.to_lowercase()) {
                Some(&i) => of(i),
                // By number, which few texts do.
                None => parts.values().filter_map(|&i| of(i)).find(|(_, r)| r.as_ref().is_some_and(|r| r.eq_ignore_ascii_case(part))),
            };
            match found {
                Some((n, r)) => Some(of_part(&n, r.clone(), field).unwrap_or_else(|| format!("<Unresolved: {}:{field}>", r.unwrap_or_default()))),
                None if self.kind == KB_DOC_BOARD => Some(format!("<Unresolved: {name}>")),
                // Only ask the hierarchy for names this scene actually uses.
                None => {
                    self.remote_keys.borrow_mut().insert(name.to_owned());
                    self.remote.get(name).cloned()
                }
            }
        });
        if !expanded.contains("@{") {
            return expanded;
        }
        let ext = if self.kind == KB_DOC_BOARD { "kicad_pcb" } else { "kicad_sch" };
        evaluate(expanded, &self.folder.join(format!("{}.{ext}", self.project)))
    }
}

#[cfg(test)]
mod tests {
    use super::{date, expand, of_part, of_project};
    use crate::editors::sexpr::parse;

    #[test]
    #[ignore = "Blood EvaluateText dispatch"]
    fn expressions_use_the_visible_sheet_number() {
        let mut doc = super::Doc::default();
        doc.borrowed = true; // No live document handle in this test.
        doc.kind = super::KB_DOC_SCHEMATIC;
        doc.place.page = "3".into();
        let vars = std::cell::OnceCell::new();
        let label = "Out@{(${#}-2)*8+1}";
        assert_eq!(doc.spelled(label, "", None, &vars), "Out9");
        doc.place.page = "4".into();
        assert_eq!(doc.spelled(label, "", None, &vars), "Out17");
        assert_eq!(doc.spelled(r"\@{1+2}", "", None, &vars), "@{1+2}");
        let vars = std::cell::OnceCell::from(super::Vars { names: Default::default(), parts: Default::default() });
        let expr = "@{2*${R12:VALUE}}";
        assert_eq!(doc.spelled(expr, "", None, &vars), expr);
        assert!(doc.remote_keys.borrow().contains("R12:VALUE"));
        std::sync::Arc::make_mut(&mut doc.remote).insert("R12:VALUE".into(), "45".into());
        assert_eq!(doc.spelled(expr, "", None, &vars), "90");
        doc.kind = super::KB_DOC_BOARD;
        assert_eq!(doc.spelled("${LAYER} @{2+3}", "F.Cu", None, &vars), "F.Cu 5");
    }

    #[test]
    fn names_are_written_out() {
        let find = |n: &str| match n {
            "A" => Some("one".to_owned()),
            "B" => Some("${A} and ${C}".to_owned()),
            "N" => Some("A".to_owned()),
            "LOOP" => Some("${LOOP}!".to_owned()),
            _ => None,
        };
        let says = |t: &str| expand(t, &find);
        assert_eq!(says("x ${A}, ${B}"), "x one, one and ${C}");
        assert_eq!(says("${${N}} \\${A} ${unclosed"), "one ${A} ${unclosed");
        assert_eq!(says("${DRC_ERROR too wide}ok"), "ok");
        assert!(says("${LOOP}").len() < 30);
    }
    #[test]
    fn marks_are_written_out() {
        assert_eq!(super::plain("1{dblquote} a{slash}b ~{RST{slash}X} ${A} {odd} {open"), "1\" a/b ~{RST/X} ${A} {odd} {open");
        let old = parse(r#"(module "A:B" (fp_text reference "U1") (fp_text value "V"))"#).unwrap();
        assert_eq!(of_part(&old, None, "REFERENCE").unwrap(), "U1");
    }
    #[test]
    fn a_schematic_outside_a_project_has_no_project_name() {
        let mut doc = super::Doc::default();
        doc.borrowed = true;
        doc.kind = super::KB_DOC_SCHEMATIC;
        let vars = std::cell::OnceCell::from(super::Vars {
            names: [("PROJECTNAME".into(), "demo".into())].into(),
            parts: Default::default(),
        });
        doc.place.name = "Power".into();
        doc.place.file = "demo.kicad_sch".into();
        let text = "${PROJECTNAME}:${SHEETNAME}:${SHEETFILE}";
        assert_eq!(doc.spelled(text, "", None, &vars), "demo:Power:demo.kicad_sch");
        doc.place.projectless = true;
        doc.place.name = "Root".into();
        assert_eq!(doc.spelled(text, "", None, &vars), ":Root:demo.kicad_sch");
    }

    #[test]
    fn sheets_say_where_they_are() {
        let place = super::Place { page: "3".into(), count: "5".into(), name: "In".into(), path: "/Power/In/".into(), file: "in.kicad_sch".into(), projectless: false, project_file: None, inner: vec![("x".into(), "4".into(), "Fuse".into(), "sub/fuse.kicad_sch".into())] };
        assert_eq!(place.says("SHEETFILE", None).unwrap(), "in.kicad_sch");
        assert_eq!(place.says("SHEETFILE", Some("x")).unwrap(), "sub/fuse.kicad_sch");
        let says = |inner| ["#", "##", "SHEETNAME", "SHEETPATH"].map(|n| place.says(n, inner).unwrap());
        assert_eq!(says(None), ["3", "5", "In", "/Power/In/"]);
        assert_eq!(says(Some("x")), ["4", "5", "Fuse", "/Power/In/Fuse/"]);
        assert_eq!(place.says("#", Some("y")), None);
    }
    #[test]
    fn subfolder_child_resolves_project_vars_and_worksheet_template() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let pro = dir.path().join("demo.kicad_pro");
        std::fs::write(
            &pro,
            r#"{"meta":{"filename":"demo.kicad_pro","version":3},"text_variables":{"REV_TAG":"R9"},"schematic":{"page_layout_descr_file":"${KIPRJMOD}/custom.kicad_wks"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("custom.kicad_wks"),
            r#"(kicad_wks (tbtext "${REV_TAG}" (pos 10 5)))"#,
        )
        .unwrap();

        let mut doc = super::Doc::default();
        doc.borrowed = true;
        doc.kind = super::KB_DOC_SCHEMATIC;
        doc.folder = sub;
        doc.project = "demo".into();

        // Without Place.project_file, a same-stem child under sub/ looks in sub/ and misses both.
        assert!(doc.load_layout(true).template.is_none());
        assert_eq!(doc.vars().names.get("REV_TAG"), None);

        // With Place.project_file set to the parent project, both resolve from demo.kicad_pro's dir.
        doc.place.project_file = Some(pro);
        let layout = doc.load_layout(true);
        assert!(layout.template.is_some());
        assert_eq!(layout.variables.get("REV_TAG").map(String::as_str), Some("R9"));
        assert_eq!(doc.vars().names.get("REV_TAG").map(String::as_str), Some("R9"));
    }

    #[test]
    #[ignore = "Blood engine"]
    fn subfolder_child_reloads_custom_worksheet_via_show_place() {
        use crate::engine::Session;
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let pro = dir.path().join("demo.kicad_pro");
        let child = sub.join("demo.kicad_sch");
        std::fs::write(
            &pro,
            r#"{"meta":{"filename":"demo.kicad_pro","version":3},"text_variables":{"STAMP":"S42"},"schematic":{"page_layout_descr_file":"${KIPRJMOD}/custom.kicad_wks"}}"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("custom.kicad_wks"),
            r#"(kicad_wks (tbtext "WKS:${STAMP}" (pos 10 5)))"#,
        )
        .unwrap();
        // No text variables on the child sheet itself, so self.placed stays false.
        std::fs::write(
            &child,
            r#"(kicad_sch (version 20260306) (uuid "00000000-0000-4000-8000-000000000003"))"#,
        )
        .unwrap();

        let mut doc = super::open_doc(&child).unwrap();
        let _ = doc.scene().unwrap();
        assert!(doc.layout.as_ref().unwrap().template.is_none());
        assert!(!doc.placed.get());

        let _ = doc.show_copy("demo", "/00000000-0000-4000-8000-000000000001/00000000-0000-4000-8000-000000000002").unwrap();
        let child_place = super::Place {
            page: "2".into(),
            count: "2".into(),
            name: "Sub".into(),
            path: "/Sub/".into(),
            file: "sub/demo.kicad_sch".into(),
            projectless: false,
            project_file: Some(pro),
            inner: vec![],
        };
        assert!(doc.show_place(child_place.clone()).unwrap());
        let layout = doc.layout.as_ref().unwrap();
        assert!(layout.template.is_some());
        assert_eq!(layout.variables.get("STAMP").map(String::as_str), Some("S42"));
        assert!(!doc.show_place(child_place).unwrap());
    }

    #[test]
    fn days_are_dates() {
        assert_eq!([0, 59, 19782, 20811].map(date), [[1970, 1, 1], [1970, 3, 1], [2024, 2, 29], [2026, 12, 24]]);
    }
    #[test]
    fn parts_say_what_they_are() {
        let n = parse(r#"(footprint "R_SMD:R_0402" (layer "B.Cu") (property "Reference" "R7") (property "MPN" "X1") (pad "2" smd rect (net 5 "/a/SDA") (pinfunction "B")))"#).unwrap();
        let says = |name| of_part(&n, None, name);
        assert_eq!([says("REFERENCE"), says("mpn"), says("FOOTPRINT_NAME"), says("SHORT_NET_NAME(2)")].map(Option::unwrap), ["R7", "X1", "R_0402", "SDA"]);
        assert_eq!(says("NOTHING"), None);
        assert_eq!(of_project(&serde_json::json!({"text_variables": {"B": "2", "A": 1}})), [("A".into(), "1".into()), ("B".into(), "2".into())]);
    }

    /// Prints every text of KICAD_TEST_FILE as it is shown.
    #[test]
    #[ignore = "KICAD_TEST_FILE"]
    fn texts_as_shown() {
        use crate::canvas::Shape;
        let mut doc = crate::engine::Document::open(std::env::var_os("KICAD_TEST_FILE").unwrap().as_ref()).unwrap();
        for item in doc.scene().unwrap().items() {
            if let Shape::Strokes(_, _, _, t) | Shape::Text(_, t, ..) = &item.shape {
                println!("SHOWN {}", serde_json::to_string(t).unwrap());
            }
        }
    }
}

#[test]
fn assembly_tokens_have_kicad_scope_and_empty_base() {
    let config = serde_json::json!({"schematic":{"variants":[
        {"name":"Alt","description":"Low power"},{"name":"A","description":"Standard"}
    ]}});
    for (schematic, variant, expected) in [
        (true, "Alt", "Alt/Alt/Low power"),
        (true, "", "//"),
        (false, "", "/${VARIANTNAME}/"),
    ] {
        let mut names = HashMap::new();
        assembly_vars(&mut names, schematic, &config, variant);
        assert_eq!(expand("${VARIANT}/${VARIANTNAME}/${VARIANT_DESC}", &|key| names.get(key).cloned()), expected);
    }
}
