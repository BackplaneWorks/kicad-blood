//! Update Schematic from PCB: the choices, the list of what changes, and the one step that does it.
use super::*;
use crate::engine::{BackKind, BackLine, BackOptions, SchematicUpdate, plan_back_annotation, steps::together};
use ui::{Icon, icon};

/// Rows that are drawn; the rest is counted.
const SHOWN: usize = 400;

#[derive(Default)]
pub(super) struct BackAnnotation {
    options: BackOptions,
    lines: Vec<BackLine>,
    warnings: Vec<String>,
    /// Why there is no list, or why it was not carried out.
    status: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Choice {
    Relink,
    References,
    Footprints,
    Values,
    Nets,
    Attributes,
    Fields,
    Units,
    Pins,
}
use Choice::*;

const CHOICES: [(Choice, &str); 9] = [
    (References, "References"),
    (Values, "Values"),
    (Footprints, "Footprint assignments"),
    (Attributes, "Attributes: do not populate, BOM, simulation, position files"),
    (Fields, "Other fields"),
    (Nets, "Net names, on labels"),
    (Units, "Exchange units before changing labels"),
    (Pins, "Exchange pins before changing labels, where they do the same"),
    (Relink, "Link footprints to symbols again by their references"),
];

fn chosen(o: &mut BackOptions, choice: Choice) -> &mut bool {
    match choice {
        Relink => &mut o.relink,
        References => &mut o.references,
        Footprints => &mut o.footprints,
        Values => &mut o.values,
        Nets => &mut o.nets,
        Attributes => &mut o.attributes,
        Fields => &mut o.fields,
        Units => &mut o.units,
        Pins => &mut o.pins,
    }
}

fn kind(kind: BackKind) -> &'static str {
    match kind {
        BackKind::Link => "Link",
        BackKind::Reference => "Reference",
        BackKind::Unit => "Unit",
        BackKind::Pin => "Pin",
        BackKind::Footprint => "Footprint",
        BackKind::Value => "Value",
        BackKind::Attribute => "Attribute",
        BackKind::Field => "Field",
        BackKind::Net => "Net",
    }
}

fn changes(n: usize) -> String {
    if n == 1 { "1 change".into() } else { format!("{n} changes") }
}

impl KicadBloodPane {
    pub(super) fn open_back_annotation(&mut self) {
        self.back_annotation = Some(BackAnnotation::default());
        self.plan_back();
    }
    /// The board's own schematic, read when it is not open yet.
    fn bring_schematic(&mut self) -> Result<(), String> {
        if self.sheets.contains_key(&EditorMode::Schematic) {
            return Ok(());
        }
        let board = self.sheets.get(&EditorMode::Pcb).ok_or("Open the board or its schematic first")?.doc.path().to_owned();
        let root = board.with_extension("kicad_sch");
        if !root.is_file() {
            return Err("This board has no schematic beside it".into());
        }
        let loaded = Sheet::load(&root, self.canvas_frame.get())?;
        self.hierarchy.load_root(&root)?;
        self.sheets.insert(EditorMode::Schematic, Sheet::new(loaded));
        Ok(())
    }
    /// What the board, as it is now, would change in the saved schematic.
    fn back_plan(&mut self) -> Result<(SchematicUpdate, BackOptions), String> {
        let options = self.back_annotation.as_ref().map(|b| b.options).unwrap_or_default();
        self.bring_schematic()?;
        self.bring_board()?;
        let root = self.schematic_root_path().ok_or("This board has no schematic beside it")?;
        if self.dirty(EditorMode::Schematic) {
            return Err("Save the schematic first".into());
        }
        let board = self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board too")?;
        if !is_file(&root, &board.doc.path().with_extension("kicad_sch")) {
            return Err(format!("{} belongs to another schematic", board.doc.path().display()));
        }
        let tree = crate::editors::schematic_hierarchy::HierarchyTree::from_root(&root)?;
        Ok((plan_back_annotation(&tree, &board.doc.text()?, options)?, options))
    }
    fn plan_back(&mut self) {
        let made = self.back_plan();
        let Some(dialog) = &mut self.back_annotation else { return };
        (dialog.lines, dialog.warnings, dialog.status) = match made {
            Ok((plan, _)) => (plan.lines, plan.warnings, None),
            Err(why) => (vec![], vec![], Some(why)),
        };
    }
    /// Carry out the list on screen: all sheets and the board's links, or nothing.
    fn run_back(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (plan, options) = self.back_plan()?;
        if self.back_annotation.as_ref().is_none_or(|b| b.lines != plan.lines) {
            return Err("The board or the schematic changed. Look at the new list, then update".into());
        }
        if plan.lines.is_empty() {
            return Err("The schematic matches the board".into());
        }
        const LABEL: &str = "Update schematic from PCB";
        let files: Vec<PathBuf> = plan.sheets.iter().map(|s| s.0.clone()).collect();
        together(|| {
            if !plan.board.is_empty() {
                self.sheets.get_mut(&EditorMode::Pcb).ok_or("Open the board too")?.doc.rewrite(LABEL, &plan.board)?;
            }
            let written = self.on_sheets(&files, |file, doc| {
                let items = plan.sheets.iter().find(|s| s.0 == *file).map(|s| s.1.as_slice()).unwrap_or_default();
                doc.rewrite(LABEL, items)
            });
            if written.is_err() && !plan.board.is_empty() {
                self.sheets.get_mut(&EditorMode::Pcb).ok_or("The board was closed meanwhile")?.doc.take_back()?;
            }
            written
        })?;
        if !plan.board.is_empty() {
            self.refresh(EditorMode::Pcb)?;
        }
        self.reread_tree()?;
        self.enter(if files.is_empty() { EditorMode::Pcb } else { EditorMode::Schematic }, cx);
        // Labels give names within their sheet, which the board only learns from the schematic.
        let mut then = String::new();
        if options.nets && plan.lines.iter().any(|l| l.kind == BackKind::Net) {
            then += ". Save, then run ERC and Update PCB from Schematic";
        }
        if !plan.board.is_empty() {
            then += ". The board has new links: save it too";
        }
        let sheets = if files.len() == 1 { "1 sheet".into() } else { format!("{} sheets", files.len()) };
        self.message = Some(format!("Schematic updated from the board: {} on {sheets}, one step to undo{then}", changes(plan.lines.len())));
        Ok(())
    }
    fn back_run(&mut self, cx: &mut Context<Self>) {
        match self.run_back(cx) {
            Ok(()) => {
                self.back_annotation = None;
                self.refocus = true;
                self.sync();
            }
            Err(why) => {
                self.plan_back();
                if let Some(dialog) = &mut self.back_annotation {
                    dialog.status = Some(why);
                }
            }
        }
    }
    pub(super) fn back_annotation_key(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "escape" => {
                self.back_annotation = None;
                self.refocus = true;
            }
            "enter" => self.back_run(cx),
            _ => {}
        }
    }
}

pub(super) fn render(state: &BackAnnotation, t: &Theme, cx: &mut Context<KicadBloodPane>) -> impl IntoElement + use<> {
    let mut options = state.options;
    let toggles = CHOICES.map(|(choice, label)| {
        // The references are what the links are found by, so they stay.
        let idle = choice == References && options.relink;
        let on = *chosen(&mut options, choice) && !idle;
        div()
            .id(label)
            .w(relative(0.5))
            .py(px(3.))
            .flex()
            .items_center()
            .gap_2()
            .text_color(if idle { t.faint() } else { t.text() })
            .when(!idle, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        if let Some(dialog) = &mut this.back_annotation {
                            let on = chosen(&mut dialog.options, choice);
                            *on = !*on;
                        }
                        this.plan_back();
                        cx.notify();
                    }),
                )
            })
            .child(
                div()
                    .size(px(13.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(t.line())
                    .bg(if on { t.accent() } else { t.bg() })
                    .when(on, |d| d.child(icon(Icon::Check).size(px(10.)).text_color(t.on_accent()))),
            )
            .child(div().min_w_0().child(label))
    });

    let row = || div().px_2().py(px(4.)).border_b_1().border_color(t.panel());
    let mut list = div().id("back-changes").flex_1().min_h_0().overflow_y_scroll().bg(t.bg()).border_1().border_color(t.line());
    for w in &state.warnings {
        list = list.child(row().text_color(t.warn()).child(w.clone()));
    }
    if state.lines.is_empty() {
        let words = match &state.status {
            Some(_) => "Nothing was compared.",
            None if state.warnings.is_empty() => "The schematic already matches the board.",
            None => "Nothing else differs.",
        };
        list = list.child(row().text_color(if state.status.is_none() && state.warnings.is_empty() { t.ok() } else { t.dim() }).child(words));
    }
    if state.lines.len() > SHOWN {
        list = list.child(row().text_color(t.faint()).child(format!("The first {SHOWN} of {}", changes(state.lines.len()))));
    }
    for l in state.lines.iter().take(SHOWN) {
        list = list.child(
            row()
                .flex()
                .gap_2()
                .child(div().w(px(66.)).flex_none().text_color(t.accent()).child(kind(l.kind)))
                .child(div().w(px(130.)).flex_none().truncate().child(l.reference.clone()))
                .child(div().flex_1().min_w_0().text_color(t.dim()).child(l.detail.clone())),
        );
    }

    let ready = !state.lines.is_empty();
    let summary = match (&state.status, state.lines.len()) {
        (Some(why), _) => why.clone(),
        (None, 0) => "Nothing to change.".into(),
        (None, n) => format!("{}. One step to undo.", changes(n)),
    };
    let button = |id: &'static str, label: &'static str| div().id(id).flex_none().px_3().py(px(5.)).child(label);
    div().absolute().inset_0().flex().items_center().justify_center().occlude().bg(t.overlay_backdrop()).child(
        div()
            .w(px(720.))
            .h(px(560.))
            .max_h(relative(0.94))
            .flex()
            .flex_col()
            .bg(t.panel())
            .border_1()
            .border_color(t.rule())
            .text_size(px(11.))
            .text_color(t.text())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(t.raise())
                    .border_b_1()
                    .border_color(t.line())
                    .text_size(px(12.))
                    .child(icon(Icon::UpdateSchematic).size(px(15.)).text_color(t.accent()))
                    .child("Update Schematic from PCB"),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .p_3()
                    .gap_2()
                    .child(div().text_color(t.dim()).child("What the symbols take over from their footprints:"))
                    .child(div().flex().flex_wrap().children(toggles))
                    .child(list),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .bg(t.raise())
                    .border_t_1()
                    .border_color(t.line())
                    .child(div().flex_1().min_w_0().text_color(if state.status.is_some() { t.warn() } else { t.dim() }).child(summary))
                    .child(button("back-close", "Cancel").cursor_pointer().bg(t.panel()).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.back_annotation_key("escape", cx);
                            cx.notify();
                        }),
                    ))
                    .child(
                        button("back-run", "Update Schematic")
                            .bg(if ready { t.accent() } else { t.line() })
                            .text_color(if ready { t.on_accent() } else { t.dim() })
                            .when(ready, |d| {
                                d.cursor_pointer().on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                                        this.back_run(cx);
                                        cx.notify();
                                    }),
                                )
                            }),
                    ),
            ),
    )
}
