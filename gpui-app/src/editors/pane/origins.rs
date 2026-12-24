//! The board's two origins: where drill and placement files count from, and where the grid starts.
use super::*;
use crate::editors::sexpr::{Sexpr, list, num};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Drill,
    Grid,
}
impl Origin {
    fn key(self) -> &'static str {
        match self {
            Self::Drill => "aux_axis_origin",
            Self::Grid => "grid_origin",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Drill => "Drill origin",
            Self::Grid => "Grid origin",
        }
    }
}

/// `setup` with this origin where KiCad writes it. None when it is there already.
fn moved(setup: &Sexpr, origin: Origin, to: XY) -> Option<Sexpr> {
    let to = to.map(|v| (v * 1e6).round() / 1e6 + 0.);
    if setup.xy(origin.key()).unwrap_or_default() == to {
        return None;
    }
    let mut setup = setup.clone();
    let items = setup.items_mut();
    items.retain(|n| n.key() != origin.key());
    // KiCad leaves out one at the page's corner.
    if to != [0.; 2] {
        let after = |n: &Sexpr| {
            matches!(n.key(), "drill_symbol_profile" | "pcbplotparams") || origin == Origin::Drill && n.key() == Origin::Grid.key()
        };
        let at = items.iter().position(after).unwrap_or(items.len());
        items.insert(at, list(origin.key(), to.map(num)));
    }
    Some(setup)
}

impl Sheet {
    /// Read where the origins are now, for the grid and their marks.
    pub(super) fn show_origins(&mut self) {
        let setup = self.doc.section("setup").ok();
        let of = |o: Origin| setup.as_ref().and_then(|s| s.xy(o.key())).unwrap_or_default();
        (self.view.drill_at, self.view.grid_at) = (of(Origin::Drill), of(Origin::Grid));
    }
    /// Where a click goes: a point of an item close by, or else the grid. Shift leaves out the
    /// items and Ctrl the grid.
    pub(super) fn aimed(&self, raw: XY, mods: Mods) -> XY {
        let near = if mods.shift { None } else { self.scene.anchor(raw, 10. / self.view.px_per_mm()) };
        near.unwrap_or_else(|| if mods.ctrl { raw } else { self.view.snap(raw) })
    }
}

impl Sheet {
    /// The point that a click or the pointer means to the tool in hand.
    pub(super) fn meant(&mut self, raw: XY, mods: Mods) -> XY {
        if self.tools.takes_points() {
            let at = self.aimed(raw, mods);
            self.view.magnet = Some(at);
            return at;
        }
        self.view.magnet = None;
        self.view.snap(raw)
    }
}

impl KicadBloodPane {
    /// The next click says where the origin goes.
    pub(super) fn take_origin(&mut self, origin: Origin) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        sheet.tools.cancel();
        sheet.tools.set_mode(Mode::Select);
        self.placing = Some(origin);
        self.message = Some(format!("{}: click its new place. Shift leaves out items, Ctrl the grid, Esc cancels", origin.name()));
        Ok(())
    }
    pub(super) fn put_origin(&mut self, origin: Origin, to: XY) -> Result<(), String> {
        self.placing = None;
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let mils = self.ui.status_bar.use_mils;
        let sheet = self.sheet()?;
        sheet.view.magnet = None;
        let name = origin.name();
        let Some(setup) = moved(&sheet.doc.section("setup")?, origin, to) else {
            self.message = Some(format!("{name} is there already"));
            return Ok(());
        };
        sheet.doc.put_sections(name, &[setup])?;
        self.refresh(EditorMode::Pcb)?;
        self.message = Some(match to {
            [0., 0.] => format!("{name} is at the page's corner again"),
            [x, y] => format!("{name} at {}, {}", ui::format_coord(x, mils), ui::format_coord(y, mils)),
        });
        Ok(())
    }
    /// The pointer moved or clicked while an origin waits for its place. True when that was all.
    pub(super) fn aim_origin(&mut self, raw: XY, mods: Mods, click: bool) -> bool {
        let Some(origin) = self.placing else { return false };
        let board = self.mode() == EditorMode::Pcb;
        let Ok(sheet) = self.sheet() else { return false };
        // Another page or tool ends it.
        if !board || *sheet.tools.mode() != Mode::Select {
            self.drop_origin();
            return false;
        }
        let at = sheet.aimed(raw, mods);
        sheet.view.magnet = Some(at);
        if click {
            let done = self.put_origin(origin, at);
            self.say(done);
        }
        true
    }
    /// Stop waiting for a click. True when something waited.
    pub(super) fn drop_origin(&mut self) -> bool {
        if self.placing.take().is_none() {
            return false;
        }
        if let Some(sheet) = self.sheets.get_mut(&EditorMode::Pcb) {
            sheet.view.magnet = None;
        }
        self.message = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Origin, moved};
    use crate::{editors::sexpr::parse, engine::Document};

    #[test]
    fn an_origin_goes_where_kicad_writes_it() {
        let setup = parse("(setup (filling no) (grid_origin 5 6) (pcbplotparams (mode 1)))").unwrap();
        let one = moved(&setup, Origin::Drill, [10.0000004, -2.5]).unwrap();
        assert_eq!(one.compact(), "(setup (filling no) (aux_axis_origin 10 -2.5) (grid_origin 5 6) (pcbplotparams (mode 1)))");
        assert_eq!(moved(&one, Origin::Drill, [10., -2.5]), None);
        let none = moved(&one, Origin::Grid, [0., 0.]).unwrap();
        assert_eq!(none.compact(), "(setup (filling no) (aux_axis_origin 10 -2.5) (pcbplotparams (mode 1)))");
        assert_eq!(moved(&none, Origin::Grid, [0., 0.]), None);
        let last = moved(&parse("(setup)").unwrap(), Origin::Grid, [1., 2.]).unwrap();
        assert_eq!(last.compact(), "(setup (grid_origin 1 2))");
    }

    /// Both origins move on a real board and an undo gives back the same bytes.
    #[test]
    #[ignore = "requires KICAD_TEST_BOARD, KICAD_TEST_OUT and the real Blood library"]
    fn origins_on_a_real_board() {
        let env = |k: &str| std::path::PathBuf::from(std::env::var_os(k).unwrap());
        let mut doc = Document::open(&env("KICAD_TEST_BOARD")).unwrap();
        let before = doc.text().unwrap();
        for (origin, to) in [(Origin::Drill, [12.345678, -3.5]), (Origin::Grid, [100.1, 50.2])] {
            let setup = moved(&doc.section("setup").unwrap(), origin, to).unwrap();
            doc.put_sections(origin.name(), &[setup]).unwrap();
            assert_eq!(doc.section("setup").unwrap().xy(origin.key()), Some(to));
        }
        let after = doc.text().unwrap();
        println!("result: {} lines become {}", before.lines().count(), after.lines().count());
        std::fs::write(env("KICAD_TEST_OUT").join("origins.kicad_pcb"), &after).unwrap();
        doc.undo().unwrap();
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
}
