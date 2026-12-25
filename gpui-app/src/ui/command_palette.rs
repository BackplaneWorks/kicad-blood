//! Command Palette overlay (`Ctrl+K` / `Ctrl+Shift+P`) with fuzzy subsequence matching
//! and KiCad-compatible hotkey hints.

use gpui::{MouseButton, SharedString, div, prelude::*, px};

use crate::theme::Theme;
use crate::ui::{Icon, UiAction, UiCallback, icon};

/// A single executable command in the Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandEntry {
    pub id: String,
    pub label: String,
    pub category: String,
    pub shortcut: String,
}

impl CommandEntry {
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        category: impl Into<String>,
        shortcut: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            category: category.into(),
            shortcut: shortcut.into(),
        }
    }
}

/// Command Palette open/query/selection state.
#[derive(Debug, Clone)]
pub struct CommandPaletteState {
    pub is_open: bool,
    pub query: String,
    pub selected_index: usize,
    pub commands: Vec<CommandEntry>,
}

impl Default for CommandPaletteState {
    fn default() -> Self {
        Self {
            is_open: false,
            query: String::new(),
            selected_index: 0,
            commands: default_commands(),
        }
    }
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.is_open = true;
        self.query.clear();
        self.selected_index = 0;
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.query.clear();
        self.selected_index = 0;
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.selected_index = 0;
    }

    pub fn filtered(&self) -> Vec<&CommandEntry> {
        filter_commands(&self.query, &self.commands)
    }
}

/// Default KiCad command catalog.
pub fn default_commands() -> Vec<CommandEntry> {
    vec![
        CommandEntry::new("file.open", "Open Project, Schematic, Board or Library...", "File", "Ctrl+O"),
        CommandEntry::new("file.save", "Save Document", "File", "Ctrl+S"),
        CommandEntry::new("file.save_as", "Save Document As...", "File", "Ctrl+Shift+S"),
        CommandEntry::new(
            "file.export",
            "Export Gerbers / Drill / BOM / POS / IPC-2581 / DXF / STEP / VRML / GLB",
            "File",
            "Ctrl+E",
        ),
        CommandEntry::new("file.print", "Print Board or Schematic", "File", "Ctrl+P"),
        CommandEntry::new("file.export_older", "Export for Older KiCad Version — 10.0 or 9.0", "File", ""),
        CommandEntry::new("file.import_graphics", "Import Graphics — DXF or SVG", "File", "Ctrl+Shift+F"),
        CommandEntry::new("file.export_gerbers", "Export Gerbers (RS-274X)", "Export", ""),
        CommandEntry::new("file.export_drill", "Export Excellon Drill", "Export", ""),
        CommandEntry::new("file.export_bom", "Export BOM (.csv)", "Export", ""),
        CommandEntry::new("file.export_pos", "Export Component Position (.pos)", "Export", ""),
        CommandEntry::new("file.export_ipc2581", "Export IPC-2581 (.xml)", "Export", ""),
        CommandEntry::new("file.export_ipcd356", "Export IPC-D-356 Netlist (.d356)", "Export", ""),
        CommandEntry::new("file.export_gencad", "Export GenCAD (.cad)", "Export", ""),
        CommandEntry::new("file.export_dxf", "Export DXF Drawing (.dxf)", "Export", ""),
        CommandEntry::new("file.export_stats", "Export Board Statistics (.json)", "Export", ""),
        CommandEntry::new("file.export_stackup", "Export Layer Stackup (.csv)", "Export", ""),
        CommandEntry::new("file.export_netlist", "Export Schematic Netlist (.net)", "Export", ""),
        CommandEntry::new("file.export_step", "Export STEP 3D Model", "Export", ""),
        CommandEntry::new("file.export_vrml", "Export VRML 3D Model (.wrl)", "Export", ""),
        CommandEntry::new("file.export_glb", "Export glTF Binary 3D (.glb)", "Export", ""),
        CommandEntry::new("file.export_brep", "Export OpenCascade BREP (.brep)", "Export", ""),
        CommandEntry::new("file.export_stl", "Export STL 3D Mesh (.stl)", "Export", ""),
        CommandEntry::new("file.export_ply", "Export PLY 3D Mesh (.ply)", "Export", ""),
        CommandEntry::new("file.export_xao", "Export OpenCascade XAO (.xao)", "Export", ""),
        CommandEntry::new("file.export_idf", "Export IDFv3 Mechanical CAD (.emn)", "Export", ""),
        CommandEntry::new("edit.undo", "Undo", "Edit", "Ctrl+Z"),
        CommandEntry::new("edit.redo", "Redo", "Edit", "Ctrl+Shift+Z"),
        CommandEntry::new("view.fit", "Zoom to Fit Board / Sheet", "View", "Home"),
        CommandEntry::new("view.split_right", "Split Right", "View", "Ctrl+\\"),
        CommandEntry::new("view.split_down", "Split Down", "View", "Ctrl+Shift+\\"),
        CommandEntry::new("view.schematic_beside", "Show Schematic Beside", "View", ""),
        CommandEntry::new("view.board_beside", "Show Board Beside", "View", ""),
        CommandEntry::new("view.3d_beside", "Show 3D View Beside", "View", ""),
        CommandEntry::new("view.close_pane", "Close Pane", "View", "Ctrl+Shift+W"),
        CommandEntry::new("view.next_pane", "Next Pane", "View", "F6"),
        CommandEntry::new("view.next_tab", "Next Tab", "View", "Ctrl+Tab"),
        CommandEntry::new("view.previous_tab", "Previous Tab", "View", "Ctrl+Shift+Tab"),
        CommandEntry::new("view.close_tab", "Close Tab", "View", "Ctrl+W"),
        CommandEntry::new("view.3d", "Open 3D Viewer (SexyRendr)", "View", "Alt+3"),
        CommandEntry::new("view.nets", "Net Inspector", "View", ""),
        CommandEntry::new("view.plan", "Routing Plan", "View", ""),
        CommandEntry::new("view.plan_view", "Routing Plan View", "View", "Ctrl+Shift+R"),
        CommandEntry::new("plan.corridor", "Draw Plan Corridor", "Route", "Ctrl+Shift+B"),
        CommandEntry::new("plan.plane", "Draw Plan Plane Region", "Route", "Ctrl+Shift+N"),
        CommandEntry::new("view.units", "Toggle Units (mm / mil)", "View", "Ctrl+U"),
        CommandEntry::new("view.grid_style", "Toggle Grid Style (Dots / Lines)", "View", ""),
        CommandEntry::new("mode.project", "Switch to Project Manager", "Mode", "Alt+0"),
        CommandEntry::new("mode.schematic", "Switch to Schematic Editor", "Mode", "Alt+1"),
        CommandEntry::new("mode.pcb", "Switch to PCB Editor", "Mode", "Alt+2"),
        CommandEntry::new("mode.symbol", "Switch to Symbol Editor", "Mode", "Alt+4"),
        CommandEntry::new("mode.footprint", "Switch to Footprint Editor", "Mode", "Alt+5"),
        CommandEntry::new("tool.select", "Select Tool", "Tool", "Esc"),
        CommandEntry::new("tool.move", "Move Selection", "Tool", "M"),
        CommandEntry::new("tool.drag", "Drag Selection", "Tool", "D"),
        CommandEntry::new("tool.drag_free", "Drag Free Angle", "Tool", "G"),
        CommandEntry::new("tool.rotate", "Rotate Selection", "Tool", "R"),
        CommandEntry::new("tool.rotate_freely", "Rotate Interactively (Board)", "Tool", if cfg!(target_os = "macos") { "Alt+R" } else { "Ctrl+R" }),
        CommandEntry::new("tool.flip", "Flip to Other Side", "Tool", "F"),
        CommandEntry::new("tool.delete", "Delete Selection", "Tool", "Del"),
        CommandEntry::new("tool.place", "Place Symbol / Footprint", "Tool", "A"),
        CommandEntry::new("tool.wire", "Draw Wire", "Tool", "W"),
        CommandEntry::new("tool.bus", "Draw Bus", "Tool", "B"),
        CommandEntry::new("tool.label", "Place Local Net Label", "Tool", "L"),
        CommandEntry::new("tool.global_label", "Place Global Label", "Tool", "Ctrl+L"),
        CommandEntry::new("tool.hier_label", "Place Hierarchical Label", "Tool", "H"),
        CommandEntry::new("tool.class_flag", "Place Net Class Flag", "Tool", ""),
        CommandEntry::new("tool.sheet", "Draw Hierarchical Sheet", "Tool", "S"),
        CommandEntry::new("tool.sheet_pin", "Place Sheet Pin", "Tool", ""),
        CommandEntry::new("tool.sheet_pins", "Place All Missing Sheet Pins", "Tool", ""),
        CommandEntry::new("edit.clean_sheet_pins", "Clean Up Sheet Pins", "Edit", ""),
        CommandEntry::new("edit.sync_sheet_pins", "Sync Sheet Pins", "Edit", ""),
        CommandEntry::new("edit.net_class", "Assign Net Class", "Edit", ""),
        CommandEntry::new("tool.next_unit", "Place Next Symbol Unit", "Tool", ""),
        CommandEntry::new("tool.bus_entry", "Place Wire to Bus Entry", "Tool", "Z"),
        CommandEntry::new("tool.unfold_bus", "Unfold Net from Bus", "Tool", "C"),
        CommandEntry::new("tool.route", "Route Track", "Tool", "X"),
        CommandEntry::new("tool.route_pair", "Route Differential Pair", "Tool", "6"),
        CommandEntry::new("tool.tune_length", "Tune Track Length", "Tool", "7"),
        CommandEntry::new("tool.tune_pair", "Tune Differential Pair Length", "Tool", "8"),
        CommandEntry::new("tool.tune_skew", "Tune Differential Pair Skew", "Tool", "9"),
        CommandEntry::new("tool.via", "Place Via", "Tool", "Ctrl+Shift+X"),
        CommandEntry::new("tool.zone", "Add Filled Zone", "Tool", "Shift+Z"),
        CommandEntry::new("tool.rule_area", "Add Rule Area (Keepout)", "Tool", "Ctrl+Shift+K"),
        CommandEntry::new("tool.fill_zones", "Fill All Zones", "Tool", "B"),
        CommandEntry::new("tool.graphic", "Draw Line / Rectangle / Circle / Arc / Polygon", "Tool", "Ctrl+Shift+L"),
        CommandEntry::new("tool.text", "Place Text", "Tool", "Ctrl+Shift+T"),
        CommandEntry::new("tool.text_box", "Draw Text Box", "Tool", ""),
        CommandEntry::new("tool.table", "Draw Table", "Tool", ""),
        CommandEntry::new("tool.picture", "Place Picture (Reference Image) from a File", "Tool", ""),
        CommandEntry::new("tool.drill_chart", "Add Drill Chart (Table of Hole Sizes) to the Board", "Tool", ""),
        CommandEntry::new("tool.stackup_table", "Add Stackup Table (Layers and Materials) to the Board", "Tool", ""),
        CommandEntry::new("tool.drill_map", "Add Drill Map (Symbols at the Holes) to the Board", "Tool", ""),
        CommandEntry::new("tool.point", "Place Point (Snap Mark) on the Board", "Tool", ""),
        CommandEntry::new("tool.barcode", "Add Barcode or QR Code to the Board", "Tool", ""),
        CommandEntry::new("tool.duplicate", "Duplicate Selection", "Tool", "Ctrl+D"),
        CommandEntry::new("tool.dimension", "Add Dimension: Aligned / Orthogonal / Radial / Leader / Centre Mark", "Tool", "Ctrl+Shift+H"),
        CommandEntry::new("tool.measure", "Measure Distance", "Tool", "Ctrl+Shift+M"),
        CommandEntry::new("tool.mirror_vertical", "Mirror Top to Bottom (Schematic)", "Tool", "Y"),
        CommandEntry::new("tool.properties", "Edit Item Properties", "Tool", "E"),
        CommandEntry::new("tools.board_statistics", "Board Statistics — Size, Areas, Pads, Vias, Holes", "Tools", ""),
        CommandEntry::new("tools.annotate", "Annotate Schematic", "Tools", ""),
        CommandEntry::new("tools.assign_footprints", "Assign Footprints to Symbols", "Tools", ""),
        CommandEntry::new("tools.bom", "Symbol Fields Table — Edit Fields of Many Parts, Part List", "Tools", ""),
        CommandEntry::new(
            "tools.update_pcb",
            "Update PCB from Schematic",
            "Tools",
            "F8",
        ),
        CommandEntry::new("tools.update_schematic", "Update Schematic from PCB (Back-Annotate)", "Tools", ""),
        CommandEntry::new("tools.spice", "SPICE Simulator — Run ngspice Circuit Simulation", "Tools", ""),
        CommandEntry::new("tools.pcb_calculator", "PCB Calculator — Track Width, Impedance, Via, Spacing, RF", "Tools", ""),
        CommandEntry::new("file.page_settings", "Page Settings — Paper and Title Block", "File", ""),
        CommandEntry::new("file.editing_options", "Editing Options: Rotation Step, Flip Direction, Wire Starting", "File", ""),
        CommandEntry::new("file.board_setup", "Board Setup: Stackup, Net Classes, Constraints, Custom Rules", "File", ""),
        CommandEntry::new("edit.cut", "Cut", "Edit", "Ctrl+X"),
        CommandEntry::new("edit.copy", "Copy", "Edit", "Ctrl+C"),
        CommandEntry::new("edit.copy_text", "Copy as Text", "Edit", "Ctrl+Shift+C"),
        CommandEntry::new("edit.paste", "Paste", "Edit", "Ctrl+V"),
        CommandEntry::new("edit.repeat", "Repeat Last Item", "Edit", "Insert"),
        CommandEntry::new("edit.autoplace", "Autoplace Fields", "Edit", "O"),
        CommandEntry::new("edit.swap", "Swap Places", "Edit", "Alt+S"),
        CommandEntry::new("edit.swap_pins", "Swap Pins", "Edit", ""),
        CommandEntry::new("edit.swap_pin_labels", "Swap Pin Labels", "Edit", ""),
        CommandEntry::new("pins.wire", "Pin Helper: Wire Selected Pins", "Edit", ""),
        CommandEntry::new("pins.no_connect", "Pin Helper: No-Connect on Selected Pins", "Edit", ""),
        CommandEntry::new("pins.label", "Pin Helper: Net Label on Selected Pins", "Edit", ""),
        CommandEntry::new("pins.hier_label", "Pin Helper: Hierarchical Label on Selected Pins", "Edit", ""),
        CommandEntry::new("pins.global_label", "Pin Helper: Global Label on Selected Pins", "Edit", ""),
        CommandEntry::new("edit.swap_unit_labels", "Swap Unit Labels", "Edit", ""),
        CommandEntry::new("edit.to_label", "Change to Local Net Label", "Edit", ""),
        CommandEntry::new("edit.to_global_label", "Change to Global Label", "Edit", ""),
        CommandEntry::new("edit.to_hier_label", "Change to Hierarchical Label", "Edit", ""),
        CommandEntry::new("edit.to_class_flag", "Change to Net Class Flag", "Edit", ""),
        CommandEntry::new("edit.to_text", "Change to Text", "Edit", ""),
        CommandEntry::new("edit.to_text_box", "Change to Text Box", "Edit", ""),
        CommandEntry::new("select.group", "Select Parent Group", "Select", ""),
        CommandEntry::new("select.connection", "Select / Expand Connection", "Select", "U"),
        CommandEntry::new("select.net", "Select All Tracks in Net", "Select", ""),
        CommandEntry::new("select.not_net", "Deselect All Tracks in Net", "Select", ""),
        CommandEntry::new("route.unroute", "Unroute Selected", "Route", ""),
        CommandEntry::new("route.delete_full", "Delete Full Track", "Route", "Shift+Del"),
        CommandEntry::new("route.width_next", "Next Track Width", "Route", "W"),
        CommandEntry::new("route.width_previous", "Previous Track Width", "Route", "Shift+W"),
        CommandEntry::new("route.via_next", "Next Via Size", "Route", "'"),
        CommandEntry::new("route.via_previous", "Previous Via Size", "Route", "\\"),
        CommandEntry::new("edit.toggle_lock", "Lock or Unlock", "Edit", "L"),
        CommandEntry::new("edit.lock", "Lock", "Edit", ""),
        CommandEntry::new("edit.unlock", "Unlock", "Edit", ""),
        CommandEntry::new("view.layer_next", "Next Copper Layer", "View", "+"),
        CommandEntry::new("view.layer_previous", "Previous Copper Layer", "View", "-"),
        CommandEntry::new("select.grab", "Grab the Nearest Unconnected Parts", "Select", "Shift+O"),
        CommandEntry::new("tool.move_each", "Move One after Another", "Tool", "Ctrl+M"),
        CommandEntry::new("via.blind", "Blind or Buried Via While Routing", "Tool", "Alt+Shift+V"),
        CommandEntry::new("via.micro", "Micro Via While Routing", "Tool", "Ctrl+V"),
        CommandEntry::new("via.stack", "Place Microvia Stack", "Tool", ""),
        CommandEntry::new("via.stack_here", "Microvia Stack at the End of the Track", "Tool", "Ctrl+Shift+V"),
        CommandEntry::new("via.stack_from", "Create Microvia Stack from Selection", "Edit", ""),
        CommandEntry::new("via.to", "Via to Another Layer...", "Tool", "<"),
        CommandEntry::new("via.blind_to", "Blind or Buried Via to Another Layer...", "Tool", "Alt+<"),
        CommandEntry::new("via.micro_to", "Micro Via to Another Layer...", "Tool", ""),
        CommandEntry::new("layer.toggle", "Front or Back Copper", "Layer", "V"),
        CommandEntry::new("select.unconnected", "Select Parts Still to Be Connected", "Select", "O"),
        CommandEntry::new("board.drill_origin", "Set Drill and Placement File Origin", "Board", ""),
        CommandEntry::new("board.drill_origin_reset", "Reset Drill and Placement File Origin", "Board", ""),
        CommandEntry::new("board.grid_origin", "Set Grid Origin", "Board", ""),
        CommandEntry::new("board.grid_origin_reset", "Reset Grid Origin", "Board", ""),
        CommandEntry::new("zone.raise", "Raise Zone Priority", "Zone", ""),
        CommandEntry::new("zone.lower", "Lower Zone Priority", "Zone", ""),
        CommandEntry::new("zone.top", "Move Zone to Top Priority", "Zone", ""),
        CommandEntry::new("zone.bottom", "Move Zone to Bottom Priority", "Zone", ""),
        CommandEntry::new("route.break", "Break Track or Wire at the Cursor", "Route", ""),
        CommandEntry::new("wire.slice", "Slice Wire", "Route", ""),
        CommandEntry::new("shape.create", "Create from Selection: Polygon, Zone or Bounding Hull", "Shape", ""),
        CommandEntry::new("shape.to_polygon", "Convert to Polygon", "Shape", ""),
        CommandEntry::new("shape.to_outline", "Convert to Polygon, Keep Line Width", "Shape", ""),
        CommandEntry::new("shape.to_zone", "Convert to Zone", "Shape", ""),
        CommandEntry::new("shape.to_rule_area", "Convert to Rule Area", "Shape", ""),
        CommandEntry::new("shape.to_lines", "Convert to Lines", "Shape", ""),
        CommandEntry::new("shape.to_tracks", "Convert to Tracks", "Shape", ""),
        CommandEntry::new("shape.to_arc", "Create Arc from Line, Track or Arc", "Shape", ""),
        CommandEntry::new("shape.keep", "Converting Keeps the Originals: On or Off", "Shape", ""),
        CommandEntry::new("shape.simplify", "Simplify Polygons or Zones", "Shape", ""),
        CommandEntry::new("shape.heal", "Heal Shapes: Join Ends that Nearly Meet", "Shape", ""),
        CommandEntry::new("shape.outset", "Outset Items: Draw around Drawings and Pads", "Shape", ""),
        CommandEntry::new("shape.fillet", "Fillet Tracks or Lines", "Shape", ""),
        CommandEntry::new("shape.chamfer", "Chamfer Lines", "Shape", ""),
        CommandEntry::new("shape.dogbone", "Dogbone Corners", "Shape", ""),
        CommandEntry::new("shape.extend", "Extend Lines to Meet", "Shape", ""),
        CommandEntry::new("shape.merge", "Merge Polygons", "Shape", ""),
        CommandEntry::new("shape.subtract", "Subtract Polygons from the Largest", "Shape", ""),
        CommandEntry::new("shape.intersect", "Intersect Polygons", "Shape", ""),
        CommandEntry::new("zone.merge", "Merge Zones", "Zone", ""),
        CommandEntry::new("zone.cutout", "Add a Zone Cutout", "Zone", "Shift+C"),
        CommandEntry::new("zone.similar", "Add a Similar Zone", "Zone", "Ctrl+Shift+."),
        CommandEntry::new("zone.duplicate", "Duplicate Zone, onto the Active Layer", "Zone", ""),
        CommandEntry::new("zone.unfill", "Unfill Selected Zones", "Zone", ""),
        CommandEntry::new("zone.unfill_all", "Unfill All Zones", "Zone", "Ctrl+B"),
        CommandEntry::new("edit.add_corner", "Add Corner, or Split a Line or Arc", "Edit", "Ins"),
        CommandEntry::new("edit.remove_corner", "Remove Corner", "Edit", "Shift+Ins"),
        CommandEntry::new("edit.move_exactly", "Move Exactly", "Edit", "Shift+M"),
        CommandEntry::new("edit.position_relative", "Position Relative To a Part or Origin", "Edit", "Shift+P"),
        CommandEntry::new("edit.array", "Create Array", "Edit", "Ctrl+T"),
        CommandEntry::new("edit.array_circle", "Create Array in a Circle", "Edit", ""),
        CommandEntry::new("edit.sheet_page", "Edit Sheet Page Number", "Edit", ""),
        CommandEntry::new("tools.text_variables", "Text Variables of the Project", "Tools", ""),
        CommandEntry::new("edit.text_graphics", "Edit Text & Graphics — Size, Font, Colour and Lines of Many", "Edit", ""),
        CommandEntry::new("edit.pad", "Pad Properties — of the Pad Under the Pointer or the Selected Footprint", "Edit", ""),
        CommandEntry::new("edit.teardrops", "Edit Teardrops — Add, Change or Remove for Pads, Vias and Tracks", "Edit", ""),
        CommandEntry::new("edit.tracks_vias", "Edit Tracks & Vias — Width, Size and Layer of Many", "Edit", ""),
        CommandEntry::new("edit.global_delete", "Global Deletions", "Edit", ""),
        CommandEntry::new("edit.cleanup_tracks", "Cleanup Tracks & Vias — Doubles, Loose Ends, Tracks in Line", "Edit", ""),
        CommandEntry::new("edit.cleanup_graphics", "Cleanup Graphics — Doubles, Rectangles, Board Outline", "Edit", ""),
        CommandEntry::new("edit.swap_layers", "Swap Layers", "Edit", ""),
        CommandEntry::new("edit.find", "Find Parts, Labels, Nets and Text", "Edit", "Ctrl+F"),
        CommandEntry::new("edit.find_next", "Find Next", "Edit", "F3"),
        CommandEntry::new("edit.replace", "Replace Text on All Sheets", "Edit", "Ctrl+Alt+F"),
        CommandEntry::new("edit.change_symbol", "Change Symbol of the Selected Parts", "Edit", ""),
        CommandEntry::new("tools.update_symbols", "Update Symbols from Library", "Tools", ""),
        CommandEntry::new("edit.change_footprint", "Change Footprint of the Selected Parts", "Edit", ""),
        CommandEntry::new("tools.update_footprints", "Update Footprints from Library", "Tools", ""),
        CommandEntry::new("align.left", "Align Left", "Align", ""),
        CommandEntry::new("align.right", "Align Right", "Align", ""),
        CommandEntry::new("align.top", "Align Top", "Align", ""),
        CommandEntry::new("align.bottom", "Align Bottom", "Align", ""),
        CommandEntry::new("align.center_h", "Align to Horizontal Center", "Align", ""),
        CommandEntry::new("align.center_v", "Align to Vertical Center", "Align", ""),
        CommandEntry::new("distribute.h", "Distribute Horizontally", "Align", ""),
        CommandEntry::new("distribute.v", "Distribute Vertically", "Align", ""),
        CommandEntry::new("view.cross_probe", "Go to the Selected Part on the Board or in the Schematic", "View", ""),
        CommandEntry::new("view.theme", "Next Theme: Dark, Light, KiCad Dark", "View", ""),
        CommandEntry::new("inspect.erc", "Run Electrical Rules Check (ERC)", "Inspect", ""),
        CommandEntry::new("inspect.drc", "Run Design Rules Check (DRC)", "Inspect", ""),
        CommandEntry::new("review.clear_focus", "Clear Review Focus", "Review", ""),
        CommandEntry::new("review.zoom_focus", "Zoom to Review Focus", "Review", ""),
        CommandEntry::new("review.cycle_dim", "Change Review Dimming", "Review", ""),
        CommandEntry::new("review.toggle_callouts", "Show or Hide Review Notes", "Review", ""),
    ]
}

/// Fuzzy subsequence score (higher is better; `None` if query is not a subsequence).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i32> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let c = candidate.to_lowercase();
    let mut c_chars = c.char_indices().peekable();
    let mut score: i32 = 0;
    let mut prev_match: Option<usize> = None;

    for qc in q.chars() {
        let mut found = None;
        for (idx, cc) in c_chars.by_ref() {
            if cc == qc {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        score += 10;
        if idx == 0 {
            score += 15;
        }
        if let Some(prev) = prev_match {
            if idx == prev + 1 {
                score += 12;
            }
        }
        prev_match = Some(idx);
    }
    if c.contains(&q) {
        score += 40;
    }
    Some(score - (c.len() as i32 / 8))
}

/// Filter and rank commands by fuzzy match against label, category, and shortcut.
pub fn filter_commands<'a>(query: &str, commands: &'a [CommandEntry]) -> Vec<&'a CommandEntry> {
    if query.trim().is_empty() {
        return commands.iter().collect();
    }
    let mut scored: Vec<(i32, usize, &CommandEntry)> = commands
        .iter()
        .enumerate()
        .filter_map(|(idx, cmd)| {
            let haystack = format!("{} {} {}", cmd.category, cmd.label, cmd.shortcut);
            let score = fuzzy_score(query, &cmd.label)
                .map(|s| s + 20)
                .or_else(|| fuzzy_score(query, &haystack))?;
            Some((score, idx, cmd))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, cmd)| cmd).collect()
}

fn command_icon(id: &str) -> Icon {
    match id {
        "file.open" => Icon::Open,
        "file.save" => Icon::Save,
        "file.save_as" => Icon::SaveAs,
        "file.print" => Icon::Print,
        "file.export" | "file.export_older" | "file.export_ipc2581" | "file.export_ipcd356" | "file.export_gencad" => Icon::Export,
        "file.import_graphics" => Icon::Import,
        "file.export_gerbers" => Icon::Plot,
        "file.export_drill" => Icon::Via,
        "file.export_bom" | "file.export_stats" => Icon::Bom,
        "file.export_pos" => Icon::PlaceFootprint,
        "file.export_dxf" => Icon::Image,
        "file.export_stackup" => Icon::Layers,
        "file.export_netlist" => Icon::Nets,
        "file.export_step"
        | "file.export_vrml"
        | "file.export_glb"
        | "file.export_brep"
        | "file.export_stl"
        | "file.export_ply"
        | "file.export_xao"
        | "file.export_idf" => Icon::Model3d,
        "edit.undo" => Icon::Undo,
        "edit.redo" => Icon::Redo,
        "view.fit" => Icon::ZoomFit,
        "view.3d" => Icon::View3d,
        "view.nets" => Icon::Nets,
        "view.plan" | "view.plan_view" | "plan.corridor" | "plan.plane" => Icon::Floorplan,
        "view.units" => Icon::UnitsMm,
        "view.grid_style" => Icon::Grid,
        "mode.project" => Icon::Project,
        "mode.schematic" => Icon::Schematic,
        "mode.pcb" => Icon::Pcb,
        "mode.symbol" => Icon::SymbolEditor,
        "mode.footprint" => Icon::FootprintEditor,
        "tool.select" => Icon::Select,
        "tool.move" => Icon::Move,
        "tool.drag" | "tool.drag_free" => Icon::Drag,
        "tool.rotate" | "tool.rotate_freely" => Icon::RotateCcw,
        "tool.flip" => Icon::Flip,
        "tool.delete" => Icon::Delete,
        "tool.place" => Icon::PlaceSymbol,
        "tool.wire" => Icon::Wire,
        "tool.label" | "edit.to_label" => Icon::Label,
        "tool.global_label" | "edit.to_global_label" => Icon::GlobalLabel,
        "tool.hier_label" | "edit.to_hier_label" | "pins.hier_label" => Icon::HierLabel,
        "tool.class_flag" | "edit.to_class_flag" => Icon::NetClass,
        "tool.sheet" => Icon::Sheet,
        "tool.sheet_pin" | "tool.sheet_pins" => Icon::SheetPin,
        "tool.next_unit" => Icon::PlaceSymbol,
        "edit.clean_sheet_pins" | "edit.sync_sheet_pins" => Icon::SheetPin,
        "edit.net_class" => Icon::NetClass,
        "tool.bus_entry" | "tool.unfold_bus" => Icon::BusEntry,
        "edit.to_text" => Icon::Text,
        "edit.to_text_box" => Icon::TextBox,
        "edit.swap" | "edit.swap_pins" | "edit.swap_pin_labels" | "edit.swap_unit_labels" => Icon::Replace,
        "tool.bus" => Icon::Bus,
        "tool.route" => Icon::RouteTrack,
        "tool.route_pair" => Icon::RouteDiffPair,
        "tool.tune_length" | "tool.tune_pair" | "tool.tune_skew" => Icon::TuneLength,
        "via.stack" | "via.stack_here" | "via.stack_from" => Icon::ViaStack,
        "tool.via" | "via.blind" | "via.micro" | "via.to" | "via.blind_to" | "via.micro_to" => Icon::Via,
        "tool.zone" => Icon::Zone,
        "tool.rule_area" => Icon::Keepout,
        "tool.fill_zones" => Icon::ZoneFill,
        "tool.graphic" => Icon::Polygon,
        "tool.text" => Icon::Text,
        "tool.text_box" => Icon::TextBox,
        "tool.table" => Icon::Table,
        "tool.barcode" => Icon::Barcode,
        "tool.point" => Icon::Point,
        "tool.drill_map" | "tool.drill_chart" => Icon::Via,
        "tool.stackup_table" => Icon::Table,
        "tool.picture" => Icon::Image,
        "tool.duplicate" => Icon::Duplicate,
        "edit.cut" => Icon::Cut,
        "edit.copy" | "edit.copy_text" => Icon::Copy,
        "edit.paste" => Icon::Paste,
        "select.group" => Icon::Group,
        "select.connection" | "select.net" | "select.not_net" => Icon::Select,
        "route.unroute" | "route.delete_full" => Icon::Delete,
        "route.width_next" | "route.width_previous" => Icon::RouteTrack,
        "route.via_next" | "route.via_previous" => Icon::Via,
        "select.unconnected" | "select.grab" => Icon::Ratsnest,
        "tool.move_each" => Icon::Move,
        "layer.toggle" => Icon::Layers,
        "edit.move_exactly" | "edit.position_relative" => Icon::Move,
        "edit.array" | "edit.array_circle" => Icon::Array,
        "edit.add_corner" | "edit.remove_corner" => Icon::BoardOutline,
        "board.drill_origin" | "board.drill_origin_reset" => Icon::Origin,
        "board.grid_origin" | "board.grid_origin_reset" => Icon::GridOrigin,
        "route.break" => Icon::RouteTrack,
        "wire.slice" => Icon::Cut,
        "edit.repeat" => Icon::Duplicate,
        "edit.autoplace" => Icon::Align,
        "shape.merge" | "zone.merge" => Icon::Merge,
        "shape.to_zone" => Icon::Zone,
        "shape.to_tracks" => Icon::RouteTrack,
        "shape.create" | "shape.to_polygon" | "shape.to_outline" | "shape.to_rule_area" | "shape.to_lines" | "shape.to_arc" | "shape.keep" | "shape.simplify" | "shape.heal" | "shape.outset" | "shape.fillet" | "shape.chamfer" | "shape.dogbone" | "shape.extend" | "shape.subtract" | "shape.intersect" => Icon::Polygon,
        "zone.cutout" | "zone.similar" | "zone.duplicate" | "zone.raise" | "zone.lower" | "zone.top" | "zone.bottom" | "zone.unfill" | "zone.unfill_all" => Icon::Zone,
        "edit.tracks_vias" => Icon::RouteTrack,
        "edit.text_graphics" | "tools.text_variables" => Icon::Text,
        "edit.global_delete" => Icon::Delete,
        "edit.sheet_page" => Icon::Sheet,
        "edit.cleanup_tracks" | "edit.cleanup_graphics" => Icon::Merge,
        "edit.swap_layers" => Icon::Layers,
        "edit.toggle_lock" | "edit.lock" | "edit.unlock" => Icon::Lock,
        "view.layer_next" | "view.layer_previous" => Icon::Layers,
        "tool.dimension" => Icon::Dimension,
        "tool.measure" => Icon::Measure,
        "tool.mirror_vertical" => Icon::MirrorVertical,
        "tool.properties" | "edit.pad" => Icon::Properties,
        "tools.annotate" => Icon::Annotate,
        "tools.bom" | "tools.board_statistics" => Icon::Table,
        "tools.assign_footprints" => Icon::PlaceFootprint,
        "tools.update_pcb" => Icon::UpdatePcb,
        "tools.update_schematic" => Icon::UpdateSchematic,
        "tools.spice" => Icon::Simulate,
        "tools.pcb_calculator" => Icon::Rules,
        "edit.replace" | "edit.change_symbol" | "tools.update_symbols" | "edit.change_footprint" | "tools.update_footprints" => Icon::Replace,
        "align.left"
        | "align.right"
        | "align.top"
        | "align.bottom"
        | "align.center_h"
        | "align.center_v" => Icon::Align,
        "distribute.h" | "distribute.v" => Icon::Distribute,
        "edit.find" | "edit.find_next" => Icon::Search,
        "view.cross_probe" => Icon::CrossProbe,
        "view.theme" => Icon::Contrast,
        "file.page_settings" => Icon::Sheet,
        "file.board_setup" | "file.editing_options" => Icon::Settings,
        "inspect.erc" => Icon::Erc,
        "inspect.drc" => Icon::Drc,
        "review.clear_focus" => Icon::Close,
        "review.zoom_focus" => Icon::ZoomSelection,
        "review.cycle_dim" => Icon::Contrast,
        "review.toggle_callouts" => Icon::Info,
        _ => Icon::Command,
    }
}

/// Render the Command Palette modal overlay when open.
pub fn render_command_palette(
    state: &CommandPaletteState,
    theme: &Theme,
    on_action: &UiCallback,
) -> impl IntoElement {
    if !state.is_open {
        return div();
    }

    let cb_close = on_action.clone();
    let matches = state.filtered();

    let mut list = div()
        .id("command-palette-scroll")
        .flex()
        .flex_col()
        .max_h(px(360.0))
        .overflow_y_scroll();
    if matches.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_3()
                .text_size(px(12.0))
                .text_color(theme.faint())
                .child("No matching commands"),
        );
    } else {
        for (idx, cmd) in matches.iter().take(24).enumerate() {
            let selected = idx == state.selected_index;
            let cmd_id = cmd.id.clone();
            let cb = on_action.clone();
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_1()
                    .cursor_pointer()
                    .bg(if selected {
                        theme.active()
                    } else {
                        theme.panel()
                    })
                    .hover(|s| s.bg(theme.hover()))
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cb(UiAction::ExecuteCommand(cmd_id.clone()), window, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(
                                icon(command_icon(&cmd.id))
                                    .size(px(14.0))
                                    .text_color(if selected {
                                        theme.accent()
                                    } else {
                                        theme.dim()
                                    }),
                            )
                            .child(
                                div()
                                    .px_1()
                                    .bg(theme.bg())
                                    .text_size(px(10.0))
                                    .text_color(theme.faint())
                                    .child(SharedString::from(cmd.category.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme.text())
                                    .child(SharedString::from(cmd.label.clone())),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme.accent())
                            .child(SharedString::from(cmd.shortcut.clone())),
                    ),
            );
        }
    }

    let query_display = if state.query.is_empty() {
        "Type a KiCad command or hotkey (e.g. route, drc, F8)...".to_string()
    } else {
        state.query.clone()
    };

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(56.0))
        .bg(theme.overlay_backdrop())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cb_close(UiAction::CloseCommandPalette, window, cx);
        })
        .child(
            div()
                .w(px(520.0))
                .flex()
                .flex_col()
                .bg(theme.panel())
                .border_1()
                .border_color(theme.rule())
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .py_2()
                        .bg(theme.raise())
                        .border_b_1()
                        .border_color(theme.line())
                        .text_size(px(12.0))
                        .text_color(if state.query.is_empty() {
                            theme.faint()
                        } else {
                            theme.text()
                        })
                        .child(icon(Icon::Search).size(px(14.0)).text_color(theme.accent()))
                        .child(SharedString::from(query_display)),
                )
                .child(list),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_filter_ranks_route_and_drc_queries() {
        let cmds = default_commands();
        let route = filter_commands("route", &cmds);
        assert!(!route.is_empty());
        assert_eq!(route[0].id, "tool.route");

        let drc = filter_commands("drc", &cmds);
        assert!(!drc.is_empty());
        assert_eq!(drc[0].id, "inspect.drc");

        let f8 = filter_commands("F8", &cmds);
        assert!(f8.iter().any(|c| c.id == "tools.update_pcb"));

        let spice = filter_commands("spice", &cmds);
        assert!(spice.iter().any(|c| c.id == "tools.spice"));
        assert_eq!(command_icon("tools.spice"), Icon::Simulate);
    }
}

#[test]
fn label_placement_and_conversion_share_distinct_icons() {
    for (kind, icon) in [
        ("label", Icon::Label),
        ("global_label", Icon::GlobalLabel),
        ("hier_label", Icon::HierLabel),
        ("class_flag", Icon::NetClass),
    ] {
        assert_eq!(command_icon(&format!("tool.{kind}")), icon);
        assert_eq!(command_icon(&format!("edit.to_{kind}")), icon);
    }
}
