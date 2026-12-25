//! The footprints that suit the symbol in the chooser, drawn, and the one it will be placed with.
use super::symbol_fields::assign::{Print, picture, print_of, read_prints, suits};
use super::*;
use crate::editors::symbol_browser::SymbolSummary;
use crate::editors::tools::Part;
use ui::{Icon, icon};

#[derive(Default)]
pub(super) struct Footprints {
    /// `None` while the libraries are read.
    prints: Option<Vec<Print>>,
    /// The symbol that `ids` are for.
    of: Option<String>,
    /// The library's own first, empty when it has none, then those that suit it.
    ids: Vec<String>,
    at: usize,
    drawn: Option<(PathBuf, canvas::Scene)>,
    view: canvas::Viewport,
    scroll: UniformListScrollHandle,
}

impl Footprints {
    fn have(&mut self, prints: Vec<Print>) {
        self.prints = Some(prints);
        self.of = None;
    }
    fn fit(&mut self, symbol: Option<&SymbolSummary>) {
        let Some(s) = symbol else { return *self = Self { prints: self.prints.take(), ..Default::default() } };
        if self.of.as_ref() == Some(&s.lib_id) {
            return;
        }
        self.of = Some(s.lib_id.clone());
        let known = |id: &&String| self.prints.iter().flatten().any(|p| p.id == **id);
        let mut ids = vec![s.footprint.clone()];
        ids.extend(s.associated.iter().filter(known).cloned());
        // KiCad offers nothing for a symbol that does not say what suits it.
        if !s.filters.is_empty() {
            let fitting = self.prints.iter().flatten().filter(|p| p.pads == s.pin_count && suits(&s.filters, p));
            ids.extend(fitting.map(|p| p.id.clone()));
        }
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        self.ids = ids;
        self.choose(0);
    }
    fn choose(&mut self, at: usize) {
        self.at = at.min(self.ids.len().saturating_sub(1));
        self.scroll.scroll_to_item(self.at, ScrollStrategy::Center);
        let id = self.ids.get(self.at);
        let file = self.prints.iter().flatten().find(|p| Some(&p.id) == id).map(|p| p.file.clone());
        if self.drawn.as_ref().map(|d| &d.0) != file.as_ref() {
            self.drawn = file.and_then(|file| Some((file.clone(), picture(&file, &mut self.view)?)));
        }
    }
    pub fn step(&mut self, by: isize) {
        let n = self.ids.len().max(1) as isize;
        self.choose((self.at as isize + by).rem_euclid(n) as usize);
    }
    /// The footprint chosen instead of the library's own.
    fn other(&self) -> String {
        if self.at == 0 { String::new() } else { self.ids.get(self.at).cloned().unwrap_or_default() }
    }
}

/// The footprint that is looked at in the list that a board places from, drawn beside it.
#[derive(Default)]
pub(super) struct Pictured {
    files: HashMap<String, PathBuf>,
    /// The one under the pointer, until a key is pressed.
    pub over: Option<String>,
    /// The last one that was asked for, and its drawing if there is one.
    drawn: Option<(String, Option<(canvas::Scene, Print)>)>,
    view: canvas::Viewport,
}
impl Pictured {
    pub fn of(files: Vec<(String, PathBuf)>) -> Self {
        Self { files: files.into_iter().collect(), ..Default::default() }
    }
    /// Reads its file, unless it is the one that is shown.
    pub fn show(&mut self, chosen: Option<&String>) {
        let Some(id) = self.over.as_ref().or(chosen).cloned() else { return self.drawn = None };
        if self.drawn.as_ref().is_some_and(|d| d.0 == id) {
            return;
        }
        let file = self.files.get(&id).cloned();
        let drawn = file.and_then(|file| Some((picture(&file, &mut self.view)?, print_of((id.clone(), file)))));
        self.drawn = Some((id, drawn));
    }
    pub fn view(&self, t: &Theme) -> Div {
        let (scene, says) = match &self.drawn {
            None => (None, ["Point at a footprint to see it".to_owned(), String::new()]),
            Some((_, None)) => (None, ["Only on this board, not in the libraries".to_owned(), String::new()]),
            Some((_, Some((scene, print)))) => (Some(scene), [format!("{} pin{}", print.pads, if print.pads == 1 { "" } else { "s" }), print.says.clone()]),
        };
        let name = self.drawn.as_ref().map(|d| d.0.clone()).unwrap_or_default();
        let line = |text: String, color| div().w_full().text_size(px(11.)).text_color(color).child(SharedString::from(text));
        div().w(px(300.)).flex_shrink_0().flex().flex_col().bg(t.raise()).border_1().border_color(t.line())
            .child(div().h(px(220.)).w_full().relative().overflow_hidden().bg(t.canvas_bg())
                .when_some(scene, |d, scene| d.child(canvas::render_themed(&self.view, scene, t))))
            .child(div().p_2().flex().flex_col().gap_1()
                .when(!name.is_empty(), |d| d.child(line(name, t.text())))
                .children(says.into_iter().filter(|s| !s.is_empty()).map(|s| line(s, t.dim()))))
    }
}

impl KicadBloodPane {
    pub(super) fn read_footprints(&mut self, cx: &mut Context<Self>) {
        self.footprints = Footprints::default();
        let Some(folder) = self.schematic_root_path().and_then(|p| Some(p.parent()?.to_owned())) else { return };
        let read = cx.background_executor().spawn(async move { read_prints(crate::engine::footprint_files(&folder)) });
        cx.spawn(async move |this, cx| {
            let prints = read.await;
            let _ = this.update(cx, |this, cx| {
                this.footprints.have(prints);
                this.fit_footprints();
                cx.notify();
            });
        }).detach();
    }
    /// After another symbol was chosen in the chooser.
    pub(super) fn fit_footprints(&mut self) {
        let symbol = self.symbol_browser.selected_symbol().cloned();
        self.footprints.fit(symbol.as_ref());
    }
    /// The unit and the footprint chosen in the chooser.
    pub(super) fn chosen_part(&self) -> Part {
        Part { unit: self.symbol_browser.selected_unit, footprint: self.footprints.other() }
    }
    /// The drawing, and the list below it.
    pub(super) fn footprint_views(&self, t: &Theme, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let t = *t;
        let f = &self.footprints;
        let says = match &f.prints {
            None => "Reading the footprints…",
            _ if f.ids.get(f.at).is_none_or(|id| id.is_empty()) => "No footprint",
            _ if f.drawn.is_none() => "Not in the libraries",
            _ => "",
        };
        let picture = div().size_full().relative().bg(t.canvas_bg())
            .when_some(f.drawn.as_ref(), |d, (_, scene)| d.child(canvas::render_themed(&f.view, scene, &t)))
            .when(!says.is_empty(), |d| d.flex().items_center().justify_center().text_size(px(11.)).text_color(t.faint()).child(says));
        let changing = self.symbol_browser.change.is_some();
        let list = uniform_list("chooser-footprints", f.ids.len(), cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
            let f = &this.footprints;
            range.filter_map(|i| Some((i, f.ids.get(i)?))).map(|(i, id)| {
                let on = f.at == i;
                let name = match (i, id.is_empty()) {
                    (_, true) => "No footprint".to_owned(),
                    (0, _) => format!("{id}  (library's own)"),
                    _ => id.clone(),
                };
                div().id(i).w_full().h(px(20.)).px_2().gap_1().flex().items_center().overflow_hidden().whitespace_nowrap().text_size(px(11.))
                    .when(on, |d| d.bg(t.active()))
                    .when(!on, |d| d.hover(move |s| s.bg(t.hover())))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.footprints.choose(i);
                        cx.notify();
                    }))
                    .child(div().w(px(12.)).flex_shrink_0().when(on, |d| d.child(icon(Icon::Check).size(px(11.)).text_color(t.accent()))))
                    .child(div().min_w_0().truncate().text_color(if on { t.text() } else { t.dim() }).child(SharedString::from(name)))
            }).collect()
        })).track_scroll(f.scroll.clone());
        let head = match f.ids.len() {
            _ if changing => "Footprint: the parts keep theirs".to_owned(),
            0 | 1 => "Footprint".to_owned(),
            n => format!("Footprint  {} of {n}  (← →)", f.at + 1),
        };
        let list = div().size_full().flex().flex_col().border_1().border_color(t.line())
            .child(div().px_2().py_1().flex_shrink_0().bg(t.raise()).text_size(px(10.)).text_color(t.dim()).child(SharedString::from(head)))
            .when(!changing, |d| d.child(list.flex_1().min_h_0()));
        [picture.into_any_element(), list.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_footprint_looked_at_is_drawn() {
        let file = std::env::temp_dir().join(format!("kb-pictured-{}.kicad_mod", std::process::id()));
        std::fs::write(&file, r#"(footprint "R" (layer "F.Cu") (descr "Two pads")
            (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu")) (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu")))"#).unwrap();
        let mut p = Pictured::of(vec![("L:R".into(), file.clone())]);
        let (own, other) = ("L:R".to_owned(), "L:Gone".to_owned());
        p.show(None);
        assert!(p.drawn.is_none());
        p.show(Some(&own));
        let (scene, print) = p.drawn.as_ref().unwrap().1.as_ref().unwrap();
        assert!(!scene.items().is_empty());
        assert_eq!((print.pads, print.says.as_str()), (2, "Two pads"));
        // The pointer goes before the arrow keys, and what is in no library has no drawing.
        p.over = Some(other);
        p.show(Some(&own));
        assert!(matches!(&p.drawn, Some((id, None)) if id == "L:Gone"));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn the_fitting_footprints_are_offered() {
        let print = |id: &str, pads| Print { id: id.into(), pads, ..Default::default() };
        let text = r#"(kicad_symbol_lib
            (symbol "Base" (property "Reference" "U") (property "Footprint" "") (property "ki_fp_filters" "SOIC*3.9x4.9mm* DIP*")
                (symbol "Base_1_1" (pin input line (number "1")) (pin input line (number "2")))
                (symbol "Base_1_2" (pin input line (number "1")) (pin input line (number "2")))
                (symbol "Base_2_1" (pin input line (number "3"))))
            (symbol "Child" (extends "Base") (property "Footprint" "P:DIP-3")))"#;
        let all = crate::editors::symbol_browser::scan_library_str("L", Path::new("L.kicad_sym"), text);
        assert_eq!(all.iter().map(|s| (s.pin_count, s.unit_count)).collect::<Vec<_>>(), [(3, 2), (3, 2)]);
        let mut f = Footprints::default();
        f.have(vec![print("P:SOIC-3_3.9x4.9mm_P1", 3), print("P:SOIC-8_3.9x4.9mm_P1", 8), print("P:DIP-3", 3), print("P:QFN-3", 3)]);
        f.fit(Some(&all[1]));
        assert_eq!(f.ids, ["P:DIP-3", "P:SOIC-3_3.9x4.9mm_P1"]);
        assert_eq!(f.other(), "");
        f.step(-1);
        assert_eq!(f.other(), "P:SOIC-3_3.9x4.9mm_P1");
        f.fit(Some(&all[0]));
        assert_eq!((f.ids.len(), f.at, f.other()), (3, 0, String::new()));
    }
}
