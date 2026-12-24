//! Text Variables: the names a project gives to words that its texts, its title blocks and its
//! fields repeat as `${NAME}`. They are in the project file, and written there at once.
use super::*;
use board_setup::{Clip, TextBox};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use ui::{Icon, icon};

pub(super) struct Variables {
    file: PathBuf,
    /// The project file as it was read.
    original: Vec<u8>,
    rows: Vec<[String; 2]>,
    /// Row and column being typed in.
    at: (usize, usize),
    text: TextBox,
    /// Names that the open files use and nothing says what they are.
    missing: Vec<String>,
    error: String,
    scroll: ScrollHandle,
}

#[derive(Clone)]
pub(super) enum Action {
    Go(usize, usize),
    Add(String),
    Remove(usize),
    Save,
    Cancel,
}

/// Those that have a meaning without the project.
fn known(name: &str) -> bool {
    const OWN: [&str; 30] = [
        "REFERENCE", "VALUE", "FOOTPRINT", "DATASHEET", "DESCRIPTION", "KEYWORDS", "LAYER", "TITLE", "ISSUE_DATE", "CURRENT_DATE",
        "CURRENT_TIME_HH_MM_SS", "CURRENT_TIME_LOCALE", "REVISION", "COMPANY", "FILENAME", "FILEPATH", "PROJECTNAME", "PROJECTPATH", "SHEETNAME", "SHEETPATH",
        "SHEETFILE", "#", "##", "VARIANT", "VARIANT_DESC", "VCSHASH", "VCSSHORTHASH", "PAPER", "KICAD_VERSION", "UNIT",
    ];
    OWN.contains(&name) || name.strip_prefix("COMMENT").is_some_and(|n| n.len() == 1)
}
/// The names in `text` that a project could give a meaning.
fn used(text: &str, out: &mut BTreeSet<String>) {
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        rest = &rest[i + 2..];
        let Some(end) = rest.find('}') else { break };
        let name = &rest[..end];
        // Those of the 3D models are folders of the computer.
        if allowed(name).is_ok() && !known(name) && !name.starts_with("KICAD") && name != "KIPRJMOD" {
            out.insert(name.to_owned());
        }
    }
}
/// KiCad's own rule for a name.
fn allowed(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("A variable needs a name".into());
    }
    match name.chars().find(|c| c.is_control() || "{}[]()%~<>\"='`;:.,&?/\\|$".contains(*c)) {
        Some(c) => Err(format!("A name cannot have {c} in it")),
        None => Ok(()),
    }
}

impl Variables {
    fn read(file: PathBuf, uses: &BTreeSet<String>) -> Result<Self, String> {
        let original = std::fs::read(&file).map_err(|e| format!("Cannot read the project file: {e}"))?;
        let project: Value = serde_json::from_slice(&original).map_err(|e| format!("The project file: {e}"))?;
        let rows: Vec<[String; 2]> = crate::engine::of_project(&project).into_iter().map(|(k, v)| [k, v]).collect();
        let missing = uses.iter().filter(|n| !rows.iter().any(|r| r[0] == **n)).cloned().collect();
        let mut new = Self { file, original, rows, at: (0, 0), text: TextBox::default(), missing, error: String::new(), scroll: ScrollHandle::new() };
        if new.rows.is_empty() {
            new.rows.push(Default::default());
        }
        new.go(0, usize::from(!new.rows[0][0].is_empty()));
        Ok(new)
    }
    /// Keeps what was typed, and goes to another cell.
    fn go(&mut self, row: usize, column: usize) {
        self.at = (row.min(self.rows.len() - 1), column);
        self.text = TextBox::line(self.rows[self.at.0][column].clone());
        self.scroll.scroll_to_item(self.at.0);
    }
    fn typed(&mut self) {
        let (row, column) = self.at;
        self.rows[row][column].clone_from(&self.text.text);
    }
    fn add(&mut self, name: String) {
        self.missing.retain(|m| *m != name);
        let column = usize::from(!name.is_empty());
        // A row that says nothing yet is as good as a new one.
        let row = self.rows.iter().position(|r| r.iter().all(String::is_empty)).unwrap_or_else(|| {
            self.rows.push(Default::default());
            self.rows.len() - 1
        });
        self.rows[row][0] = name;
        self.go(row, column);
    }
    fn remove(&mut self, row: usize) {
        self.rows.remove(row);
        if self.rows.is_empty() {
            self.rows.push(Default::default());
        }
        self.go(row.min(self.rows.len() - 1), self.at.1);
    }
    fn step(&mut self, back: bool) {
        let n = self.rows.len() * 2;
        let i = self.at.0 * 2 + self.at.1;
        if !back && i + 1 == n && self.rows.last().is_some_and(|r| !r[0].is_empty()) {
            return self.add(String::new());
        }
        let i = (i + if back { n - 1 } else { 1 }) % n;
        self.go(i / 2, i % 2);
    }
    /// The project file with these variables. The rest of it stays as it is.
    fn bytes(&self) -> Result<Vec<u8>, String> {
        let mut all = BTreeMap::new();
        for [name, value] in self.rows.iter().filter(|r| r.iter().any(|t| !t.is_empty())) {
            let name = name.trim();
            allowed(name)?;
            if all.insert(name, value).is_some() {
                return Err(format!("{name} is there twice"));
            }
        }
        let mut project: Value = serde_json::from_slice(&self.original).map_err(|e| e.to_string())?;
        let root = project.as_object_mut().ok_or("The project file is not a project")?;
        if all.is_empty() && !root.contains_key("text_variables") {
            return Ok(self.original.clone());
        }
        root.insert("text_variables".into(), json!(all));
        board_setup::project_text(&project).map(String::into_bytes)
    }
    fn save(&self) -> Result<(), String> {
        let next = self.bytes()?;
        if next != self.original {
            crate::engine::replace_unchanged(&self.file, &self.original, &next).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

impl KicadBloodPane {
    pub(super) fn open_variables(&mut self) -> Result<(), String> {
        let mut uses = BTreeSet::new();
        let file = match self.mode() {
            EditorMode::Schematic => {
                for (_, sheet) in self.sheets_now()? {
                    used(&sheet.text(), &mut uses);
                }
                self.hierarchy.tree.as_ref().ok_or("Open a schematic first")?.root_file.with_extension("kicad_pro")
            }
            EditorMode::Pcb => {
                let doc = &mut self.sheet()?.doc;
                used(&doc.text()?, &mut uses);
                doc.path().with_extension("kicad_pro")
            }
            _ => return Err("Text variables belong to a schematic or a board".into()),
        };
        self.variables = Some(Variables::read(file, &uses)?);
        Ok(())
    }
    pub(super) fn variables_key(&mut self, key: &str, cmd: bool, shift: bool, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some(v) = self.variables.as_mut() else { return };
        v.error.clear();
        match key {
            "escape" => return self.variables_action(Action::Cancel, cx),
            "enter" => return self.variables_action(Action::Save, cx),
            "tab" => v.step(shift),
            "up" => v.go(v.at.0.saturating_sub(1), v.at.1),
            "down" => v.go(v.at.0 + 1, v.at.1),
            _ => {
                match v.text.key(key, cmd, shift, typed) {
                    Some(Clip::Copy(text)) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                    Some(Clip::Paste) => if let Some(new) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        v.text.insert(&new);
                    },
                    None => {}
                }
                v.typed();
            }
        }
        cx.notify();
    }
    pub(super) fn variables_action(&mut self, action: Action, cx: &mut Context<Self>) {
        cx.notify();
        let Some(v) = self.variables.as_mut() else { return };
        v.error.clear();
        match action {
            Action::Go(row, column) => return v.go(row, column),
            Action::Add(name) => return v.add(name),
            Action::Remove(row) => return v.remove(row),
            Action::Save => if let Err(e) = v.save() {
                v.error = e;
                return;
            },
            Action::Cancel => {}
        }
        self.variables = None;
        self.refocus = true;
        if matches!(action, Action::Save) {
            let done = self.reread_project();
            if done.is_ok() {
                self.message = Some("Text variables saved to the project".into());
            }
            self.say(done);
            self.sync();
        }
    }
    /// Draws again what the project file says, in all that is open.
    pub(super) fn reread_project(&mut self) -> Result<(), String> {
        for sheet in self.sheets.values_mut().chain(self.parked_schematics.values_mut()) {
            sheet.doc.reread_project()?;
            sheet.refresh()?;
        }
        self.refresh(self.mode())
    }
}

pub(super) fn render(v: &Variables, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let click = |action: Action| cx.listener(move |this, _: &MouseDownEvent, _, cx| {
        cx.stop_propagation();
        this.variables_action(action.clone(), cx)
    });
    let mut rows = div().id("variables").track_scroll(&v.scroll).flex_1().min_h_0().overflow_y_scroll().px_3().py_1();
    for (i, row) in v.rows.iter().enumerate() {
        let cell = |column: usize| {
            let active = v.at == (i, column);
            let caret = active && v.text.selected().is_empty();
            let shown = if caret { format!("{}│{}", &v.text.text[..v.text.caret], &v.text.text[v.text.caret..]) } else { row[column].clone() };
            div()
                .id(("variable", i * 2 + column))
                .h(px(24.))
                .px_2()
                .flex()
                .items_center()
                .min_w_0()
                .cursor_text()
                .bg(if active && !caret { t.active() } else { t.bg() })
                .border_1()
                .border_color(if active { t.accent() } else { t.line() })
                .on_mouse_down(MouseButton::Left, click(Action::Go(i, column)))
                .child(div().truncate().child(shown))
        };
        rows = rows.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .h(px(29.))
                .child(cell(0).w(px(190.)).flex_shrink_0())
                .child(cell(1).flex_1())
                .child(
                    div()
                        .id(("variable-remove", i))
                        .flex_shrink_0()
                        .p_1()
                        .cursor_pointer()
                        .hover(|s| s.bg(t.hover()))
                        .on_mouse_down(MouseButton::Left, click(Action::Remove(i)))
                        .child(icon(Icon::Delete).size(px(13.)).text_color(t.dim())),
                ),
        );
    }
    let link = |id: SharedString, name: String, action: Action| {
        div().id(id).px_2().h(px(22.)).flex().items_center().gap_1().cursor_pointer().bg(t.raise()).hover(|s| s.bg(t.hover()))
            .on_mouse_down(MouseButton::Left, click(action)).child(icon(Icon::Plus).size(px(11.)).text_color(t.accent())).child(name)
    };
    const SHOWN: usize = 12;
    let mut more = div().flex().flex_wrap().items_center().gap_1().px_3().py_2().child(link("variable-new".into(), "New variable".into(), Action::Add(String::new())));
    if !v.missing.is_empty() {
        more = more.child(div().pl_2().text_color(t.dim()).child("Used, but not set:"));
        for name in v.missing.iter().take(SHOWN) {
            more = more.child(link(format!("variable-{name}").into(), name.clone(), Action::Add(name.clone())));
        }
        if v.missing.len() > SHOWN {
            more = more.child(div().text_color(t.dim()).child(format!("and {} more", v.missing.len() - SHOWN)));
        }
    }
    let button = |name: &'static str, action: Action, primary: bool| {
        let fg = if primary { t.on_accent() } else { t.text() };
        div().id(name).cursor_pointer().flex().items_center().gap_1().px_3().py_1().bg(if primary { t.accent() } else { t.raise() }).text_color(fg)
            .on_mouse_down(MouseButton::Left, click(action)).child(icon(if primary { Icon::Check } else { Icon::Close }).size(px(13.)).text_color(fg)).child(name)
    };
    let (say, colour) = if v.error.is_empty() { ("Write ${NAME} in a text to show its value".to_owned(), t.dim()) } else { (v.error.clone(), t.warn()) };
    div().absolute().inset_0().flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div()
            .w(px(600.))
            .max_w(relative(0.96))
            .h(px(440.))
            .max_h(relative(0.94))
            .flex()
            .flex_col()
            .bg(t.panel())
            .border_1()
            .border_color(t.rule())
            .text_size(px(12.))
            .child(
                div().flex().items_center().gap_2().p_3().bg(t.raise()).child(icon(Icon::Text).size(px(16.)).text_color(t.accent())).child("Text Variables")
                    .child(div().min_w_0().truncate().text_color(t.dim()).child(v.file.file_name().unwrap_or_default().to_string_lossy().into_owned())),
            )
            .child(div().flex().gap_2().px_3().pt_2().text_color(t.dim()).child(div().w(px(190.)).child("Name")).child("Value"))
            .child(rows)
            .child(more)
            .child(
                div().flex().items_center().gap_2().p_2().border_t_1().border_color(t.line())
                    .child(div().flex_1().min_w_0().px_1().text_color(colour).child(say))
                    .child(button("Cancel", Action::Cancel, false))
                    .child(button("Save", Action::Save, true)),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::{BTreeSet, Variables, allowed, used};

    fn open(text: &str) -> (tempfile::TempDir, Variables) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.kicad_pro");
        std::fs::write(&file, text).unwrap();
        let mut uses = BTreeSet::new();
        used("(text \"${REV} ${TITLE} ${U1:VALUE}\") ${NEW} ${KICAD10_3DMODEL_DIR}/x ${COMMENT1}", &mut uses);
        (dir, Variables::read(file, &uses).unwrap())
    }

    #[test]
    fn variables_go_into_the_project_alone() {
        let text = "{\n  \"board\": {\n    \"x\": 1.0\n  },\n  \"text_variables\": {\n    \"REV\": \"B\"\n  }\n}\n";
        let (dir, mut v) = open(text);
        assert_eq!(v.bytes().unwrap(), text.as_bytes(), "nothing changed");
        assert_eq!(v.missing, ["NEW"]);
        v.add("NEW".into());
        assert_eq!(v.at, (1, 1));
        v.text.insert("ü 1");
        v.typed();
        v.save().unwrap();
        let now = std::fs::read_to_string(dir.path().join("a.kicad_pro")).unwrap();
        assert_eq!(now, text.replace("\"REV\": \"B\"", "\"NEW\": \"ü 1\",\n    \"REV\": \"B\""));
        // Written by another meanwhile.
        assert!(v.save().is_err());
    }
    #[test]
    fn names_are_checked() {
        let (_dir, mut v) = open("{\"text_variables\": {}}");
        assert!(allowed("A B_1").is_ok() && allowed("A:B").is_err() && allowed("").is_err());
        v.rows = vec![["A".into(), "1".into()], ["A".into(), "2".into()]];
        assert!(v.bytes().unwrap_err().contains("twice"));
        v.rows = vec![[String::new(), "1".into()]];
        assert!(v.bytes().is_err());
        // A row left empty is nothing.
        v.rows = vec![Default::default()];
        assert!(v.bytes().is_ok());
    }
}
