//! KiCad's `RunAction` from the editor's socket: its action names, run as the commands here.
//!
//! Which editor a request means, what is refused and in which words is KiCad's (`api_server.cpp`,
//! `api_handler_board.cpp`, `api_handler_sch.cpp`). An action without a counterpart here is one
//! that this editor does not have.
use super::*;

/// `ApiStatusCode`
const BAD_REQUEST: u8 = 3;
const UNHANDLED: u8 = 5;
const BUSY: u8 = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    /// An id of the command palette.
    Id(&'static str),
    Run(Command),
    Unselect,
    /// No net stands out any more.
    Dim,
}
#[derive(Debug, PartialEq)]
struct Refusal(u8, String);

/// The approval of a routing plan is the person's, whoever asks here.
const PERSONS: [&str; 4] = ["accept", "reject", "approveLayer", "rejectLayer"];

const COMMON: &[(&str, Does)] = {
    use Command::*;
    use Does::*;
    &[
        ("Control.open", Run(Open)),
        ("Control.save", Run(Save)),
        ("Control.saveAs", Run(SaveAs)),
        ("Control.print", Run(Print)),
        ("Control.plot", Run(Export)),
        ("Control.pageSettings", Id("file.page_settings")),
        ("Control.exportForOlderVersion", Id("file.export_older")),
        ("Control.zoomFitScreen", Run(Fit)),
        ("Control.zoomFitObjects", Run(Fit)),
        ("Control.zoomFitSelection", Run(FitSelection)),
        ("Control.zoomIn", Run(ZoomIn)),
        ("Control.zoomOut", Run(ZoomOut)),
        ("Control.gridNext", Run(GridNext)),
        ("Control.gridPrev", Run(GridPrevious)),
        ("Control.resetLocalCoords", Run(ResetOrigin)),
        ("Control.toggleUnits", Run(Units)),
        ("Control.show3DViewer", Run(Page(EditorMode::Viewer3D))),
        ("Control.showSymbolEditor", Run(Page(EditorMode::Symbol))),
        ("Control.showFootprintEditor", Run(Page(EditorMode::Footprint))),
        ("Control.showProjectManager", Run(Page(EditorMode::Project))),
        ("Control.showCalculatorTools", Id("tools.pcb_calculator")),
        ("Control.updatePcbFromSchematic", Run(UpdatePcb)),
        ("Control.updateSchematicFromPCB", Run(UpdateSchematic)),
        ("SuiteControl.commandPalette", Run(Palette)),
        ("Control.commentToBackplane", Run(Comment)),
        ("Interactive.undo", Run(Undo)),
        ("Interactive.redo", Run(Redo)),
        ("Interactive.cut", Run(Cut)),
        ("Interactive.copy", Run(Copy)),
        ("Interactive.copyAsText", Run(CopyText)),
        ("Interactive.paste", Run(Paste)),
        ("Interactive.duplicate", Run(Duplicate)),
        ("Interactive.delete", Run(Delete)),
        ("Interactive.cancel", Run(Cancel)),
        ("Interactive.selectAll", Run(SelectAll)),
        ("Interactive.unselectAll", Unselect),
        ("InteractiveSelection.clear", Unselect),
        ("Interactive.find", Run(Find)),
        ("Interactive.findNext", Run(FindNext)),
        ("Interactive.findAndReplace", Run(Replace)),
        ("Interactive.measureTool", Run(Measure)),
    ]
};

const SCHEMATIC: &[(&str, Does)] = {
    use Command::*;
    use Does::*;
    &[
        ("Align.alignLeft", Id("align.left")),
        ("Align.alignRight", Id("align.right")),
        ("Align.alignTop", Id("align.top")),
        ("Align.alignBottom", Id("align.bottom")),
        ("Align.alignCenterX", Id("align.center_h")),
        ("Align.alignCenterY", Id("align.center_v")),
        ("EditorControl.annotate", Id("tools.annotate")),
        ("EditorControl.assignFootprints", Id("tools.assign_footprints")),
        ("EditorControl.editSymbolFields", Id("tools.bom")),
        ("EditorControl.generateBOM", Id("tools.bom")),
        ("EditorControl.editPageNumber", Id("edit.sheet_page")),
        ("EditorControl.exportNetlist", Run(Export)),
        ("EditorControl.importGraphics", Run(ImportGraphics)),
        ("EditorControl.nextUnit", Run(NextUnit)),
        ("EditorControl.highlightNet", Run(Highlight)),
        ("EditorControl.clearHighlight", Dim),
        ("EditorControl.showPcbNew", Run(Page(EditorMode::Pcb))),
        ("EditorTool.showHierarchy", Id("sch.hierarchy")),
        ("InspectionTool.runERC", Id("inspect.erc")),
        ("InteractiveDrawing.drawSheet", Run(Sheet)),
        ("InteractiveDrawing.drawTable", Run(Table)),
        ("InteractiveDrawing.drawTextBox", Run(TextBox)),
        ("InteractiveDrawing.drawRuleArea", Run(RuleArea)),
        ("InteractiveDrawing.placeBusWireEntry", Run(BusEntry)),
        ("InteractiveDrawing.placeClassLabel", Run(ClassFlag)),
        ("InteractiveDrawing.placeGlobalLabel", Run(GlobalLabel)),
        ("InteractiveDrawing.placeHierarchicalLabel", Run(HierLabel)),
        ("InteractiveDrawing.placeLabel", Run(Label)),
        ("InteractiveDrawing.placeImage", Run(Picture)),
        ("InteractiveDrawing.placeJunction", Run(Junction)),
        ("InteractiveDrawing.placeNoConnect", Run(NoConnect)),
        ("InteractiveDrawing.placeNextSymbolUnit", Run(NextUnit)),
        ("InteractiveDrawing.placePowerSymbol", Id("sch.place_power")),
        ("InteractiveDrawing.placeSchematicText", Run(Text)),
        ("InteractiveDrawing.placeSheetPin", Run(SheetPin)),
        ("InteractiveDrawing.autoplaceAllSheetPins", Run(AllSheetPins)),
        ("InteractiveDrawing.placeSymbol", Run(Place)),
        ("InteractiveDrawing.syncSheetPins", Run(SyncSheetPins)),
        ("InteractiveDrawing.syncAllSheetsPins", Run(SyncSheetPins)),
        ("InteractiveDrawingLineWireBus.drawWires", Run(Wire)),
        ("InteractiveDrawingLineWireBus.drawBuses", Run(Bus)),
        ("InteractiveDrawingLineWireBus.drawLines", Run(Line)),
        ("InteractiveDrawingLineWireBus.unfoldBus", Run(Unfold)),
        ("InteractiveEdit.assignNetclass", Run(NetClass)),
        ("InteractiveEdit.autoplaceFields", Run(AutoplaceFields)),
        ("InteractiveEdit.breakWire", Id("route.break")),
        ("InteractiveEdit.slice", Id("wire.slice")),
        ("InteractiveEdit.changeSymbol", Run(ChangeSymbol)),
        ("InteractiveEdit.updateSymbols", Run(UpdateSymbols)),
        ("InteractiveEdit.cleanupSheetPins", Run(CleanSheetPins)),
        ("InteractiveEdit.editTextAndGraphics", Id("edit.text_graphics")),
        ("InteractiveEdit.lock", Run(Lock)),
        ("InteractiveEdit.unlock", Run(Unlock)),
        ("InteractiveEdit.toggleLock", Run(ToggleLock)),
        ("InteractiveEdit.mirrorH", Run(Flip)),
        ("InteractiveEdit.mirrorV", Run(FlipVertical)),
        ("InteractiveEdit.rotateCCW", Run(Rotate)),
        ("InteractiveEdit.rotateCW", Run(RotateBack)),
        ("InteractiveEdit.properties", Run(Properties)),
        ("InteractiveEdit.repeatDrawItem", Run(RepeatLast)),
        ("InteractiveEdit.swap", Run(SwapPlaces)),
        ("InteractiveEdit.swapPins", Run(SwapPins)),
        ("InteractiveEdit.swapPinLabels", Run(SwapPinLabels)),
        ("InteractiveEdit.swapUnitLabels", Run(SwapUnitLabels)),
        ("InteractiveEdit.toLabel", Id("edit.to_label")),
        ("InteractiveEdit.toGLabel", Id("edit.to_global_label")),
        ("InteractiveEdit.toHLabel", Id("edit.to_hier_label")),
        ("InteractiveEdit.toCLabel", Id("edit.to_class_flag")),
        ("InteractiveEdit.toText", Id("edit.to_text")),
        ("InteractiveEdit.toTextBox", Id("edit.to_text_box")),
        ("InteractiveMove.move", Run(Move)),
        ("InteractiveMove.drag", Run(Drag)),
        ("InteractiveSelection.SelectConnection", Run(SelectConnection)),
        ("PointEditor.addCorner", Run(AddCorner)),
        ("PointEditor.removeCorner", Run(RemoveCorner)),
    ]
};

const BOARD: &[(&str, Does)] = {
    use Command::*;
    use Does::*;
    &[
        ("AlignAndDistribute.alignLeft", Id("align.left")),
        ("AlignAndDistribute.alignRight", Id("align.right")),
        ("AlignAndDistribute.alignTop", Id("align.top")),
        ("AlignAndDistribute.alignBottom", Id("align.bottom")),
        ("AlignAndDistribute.alignCenterX", Id("align.center_h")),
        ("AlignAndDistribute.alignCenterY", Id("align.center_v")),
        ("Array.createArray", Run(CreateArray)),
        ("Control.layerTop", Run(FrontLayer)),
        ("Control.layerBottom", Run(BackLayer)),
        ("Control.layerNext", Run(LayerNext)),
        ("Control.layerPrev", Run(LayerPrevious)),
        ("Control.layerToggle", Run(LayerToggle)),
        ("Control.showNetInspector", Id("view.nets")),
        ("Convert.convertToArc", Id("shape.to_arc")),
        ("Convert.convertToKeepout", Id("shape.to_rule_area")),
        ("Convert.convertToLines", Id("shape.to_lines")),
        ("Convert.convertToPoly", Id("shape.to_polygon")),
        ("Convert.convertToTracks", Id("shape.to_tracks")),
        ("Convert.convertToZone", Id("shape.to_zone")),
        ("Convert.outsetItems", Id("shape.outset")),
        ("DRCTool.runDRC", Id("inspect.drc")),
        ("EditorControl.assignNetclass", Run(NetClass)),
        ("EditorControl.boardSetup", Id("file.board_setup")),
        ("EditorControl.drillSetOrigin", Id("board.drill_origin")),
        ("EditorControl.drillResetOrigin", Id("board.drill_origin_reset")),
        ("EditorControl.exportGenCAD", Run(Export)),
        ("EditorControl.exportIDF", Run(Export)),
        ("EditorControl.exportSTEP", Run(Export)),
        ("EditorControl.exportVRML", Run(Export)),
        ("EditorControl.generateD356File", Run(Export)),
        ("EditorControl.generateDrillFiles", Run(Export)),
        ("EditorControl.generateGerbers", Run(Export)),
        ("EditorControl.generateIPC2581File", Run(Export)),
        ("EditorControl.generatePosFile", Run(Export)),
        ("EditorControl.highlightNet", Run(Highlight)),
        ("EditorControl.clearHighlight", Dim),
        ("EditorControl.lock", Run(Lock)),
        ("EditorControl.unlock", Run(Unlock)),
        ("EditorControl.toggleLock", Run(ToggleLock)),
        ("EditorControl.placeFootprint", Run(Place)),
        ("EditorControl.showEeschema", Run(Page(EditorMode::Schematic))),
        ("EditorControl.trackWidthInc", Run(WidthNext)),
        ("EditorControl.trackWidthDec", Run(WidthPrevious)),
        ("EditorControl.viaSizeInc", Run(ViaNext)),
        ("EditorControl.viaSizeDec", Run(ViaPrevious)),
        ("EditorControl.zoneDuplicate", Run(CopyZone)),
        ("EditorControl.zoneMerge", Run(MergeZones)),
        ("EditorControl.zonePriorityRaise", Id("zone.raise")),
        ("EditorControl.zonePriorityLower", Id("zone.lower")),
        ("EditorControl.zonePriorityMoveToTop", Id("zone.top")),
        ("EditorControl.zonePriorityMoveToBottom", Id("zone.bottom")),
        ("GlobalEdit.changeFootprint", Run(ChangeFootprint)),
        ("GlobalEdit.updateFootprints", Run(UpdateFootprints)),
        ("GlobalEdit.cleanupGraphics", Id("edit.cleanup_graphics")),
        ("GlobalEdit.cleanupTracksAndVias", Id("edit.cleanup_tracks")),
        ("GlobalEdit.editTeardrops", Id("edit.teardrops")),
        ("GlobalEdit.editTextAndGraphics", Id("edit.text_graphics")),
        ("GlobalEdit.editTracksAndVias", Id("edit.tracks_vias")),
        ("GlobalEdit.globalDeletions", Id("edit.global_delete")),
        ("GlobalEdit.swapLayers", Id("edit.swap_layers")),
        ("InspectionTool.ShowBoardStatistics", Id("tools.board_statistics")),
        ("InteractiveDrawing.barcode", Run(Barcode)),
        ("InteractiveDrawing.drawTable", Run(Table)),
        ("InteractiveDrawing.line", Run(Line)),
        ("InteractiveDrawing.placeDrillChart", Run(DrillChart)),
        ("InteractiveDrawing.placeDrillMap", Run(DrillMap)),
        ("InteractiveDrawing.placeImportedGraphics", Run(ImportGraphics)),
        ("InteractiveDrawing.placePoint", Run(Point)),
        ("InteractiveDrawing.placeReferenceImage", Run(Picture)),
        ("InteractiveDrawing.placeStackup", Run(StackupTable)),
        ("InteractiveDrawing.ruleArea", Run(RuleArea)),
        ("InteractiveDrawing.similarZone", Run(SimilarZone)),
        ("InteractiveDrawing.text", Run(Text)),
        ("InteractiveDrawing.textbox", Run(TextBox)),
        ("InteractiveDrawing.via", Run(Via)),
        ("InteractiveDrawing.viaStack", Run(StackPlace)),
        ("InteractiveDrawing.zone", Run(Zone)),
        ("InteractiveDrawing.zoneCutout", Run(CutZone)),
        ("InteractiveEdit.chamferLines", Id("shape.chamfer")),
        ("InteractiveEdit.dogboneCorners", Id("shape.dogbone")),
        ("InteractiveEdit.extendLines", Id("shape.extend")),
        ("InteractiveEdit.filletLines", Id("shape.fillet")),
        ("InteractiveEdit.healShapes", Id("shape.heal")),
        ("InteractiveEdit.simplifyPolygons", Id("shape.simplify")),
        ("InteractiveEdit.mergePolygons", Id("shape.merge")),
        ("InteractiveEdit.subtractPolygons", Id("shape.subtract")),
        ("InteractiveEdit.intersectPolygons", Id("shape.intersect")),
        ("InteractiveEdit.deleteFull", Run(DeleteFull)),
        ("InteractiveEdit.flip", Run(Flip)),
        ("InteractiveEdit.moveExact", Run(MoveExactly)),
        ("InteractiveEdit.properties", Run(Properties)),
        ("InteractiveEdit.rotateCcw", Run(Rotate)),
        ("InteractiveEdit.rotateCw", Run(RotateBack)),
        ("InteractiveEdit.rotateInteractive", Run(RotateFreely)),
        ("InteractiveEdit.swap", Run(SwapPlaces)),
        ("InteractiveMove.move", Run(Move)),
        ("InteractiveMove.moveIndividually", Run(MoveEach)),
        ("InteractiveRouter.BreakTrack", Id("route.break")),
        ("InteractiveRouter.DiffPair", Run(RoutePair)),
        ("InteractiveRouter.Drag45Degree", Run(Drag)),
        ("InteractiveRouter.DragFreeAngle", Run(DragFree)),
        ("InteractiveRouter.SingleTrack", Run(Route)),
        // What the board was asked to clear its selection with before KiCad renamed it.
        ("InteractiveSelection.ClearSelection", Unselect),
        ("InteractiveSelection.DeselectNet", Run(DeselectNet)),
        ("InteractiveSelection.GrabUnconnected", Run(GrabUnconnected)),
        ("InteractiveSelection.SelectConnection", Run(SelectConnection)),
        ("InteractiveSelection.SelectNet", Run(SelectNet)),
        ("InteractiveSelection.SelectUnconnected", Run(SelectUnconnected)),
        ("InteractiveSelection.unrouteSelected", Run(Unroute)),
        ("LengthTuner.TuneSingleTrack", Run(TuneLength)),
        ("LengthTuner.TuneDiffPair", Run(TunePair)),
        ("LengthTuner.TuneDiffPairSkew", Run(TuneSkew)),
        ("Plan.drawCorridor", Run(PlanCorridor)),
        ("Plan.drawPlane", Run(PlanPlane)),
        ("Plan.togglePlanView", Run(PlanView)),
        ("PointEditor.addCorner", Run(AddCorner)),
        ("PointEditor.removeCorner", Run(RemoveCorner)),
        ("PositionRelative.positionRelative", Run(PositionRelative)),
        ("ZoneFiller.zoneFillAll", Run(FillZones)),
        ("ZoneFiller.zoneUnfill", Id("zone.unfill")),
        ("ZoneFiller.zoneUnfillAll", Run(UnfillAll)),
    ]
};

/// What `action` does in the editor of `mode`. KiCad's two editors share the common ones.
fn does(action: &str, mode: EditorMode) -> Option<Does> {
    let (family, name) = action.split_once('.')?;
    let list = match (family, mode) {
        ("common", _) => COMMON,
        ("eeschema", EditorMode::Schematic) => SCHEMATIC,
        ("pcbnew", EditorMode::Pcb) => BOARD,
        _ => return None,
    };
    list.iter().find(|(n, _)| *n == name).map(|(_, d)| *d)
}

/// The editor for a request and what to do there. `frame` is KiCad's `FrameType`, 0 for none.
fn choose(action: &str, frame: u64, open: impl Fn(EditorMode) -> bool) -> Result<(EditorMode, Does), Refusal> {
    let bad = |why: String| Err(Refusal(BAD_REQUEST, why));
    let named = match frame {
        0 => None,
        2 => Some((EditorMode::Schematic, "FT_SCHEMATIC_EDITOR")),
        3 => Some((EditorMode::Pcb, "FT_PCB_EDITOR")),
        other => {
            let name = match other {
                1 => "FT_PROJECT_MANAGER".to_owned(),
                4 => "FT_SPICE_SIMULATOR".to_owned(),
                5 => "FT_SYMBOL_EDITOR".to_owned(),
                6 => "FT_FOOTPRINT_EDITOR".to_owned(),
                7 => "FT_DRAWING_SHEET_EDITOR".to_owned(),
                // An enum on the wire is 32 bits, with its sign.
                n => format!("frame {}", n as i32),
            };
            return bad(format!("RunAction: {name} does not accept actions (only FT_PCB_EDITOR and FT_SCHEMATIC_EDITOR do)"));
        }
    };
    let mode = match named {
        Some((mode, _)) => mode,
        None if action.starts_with("eeschema.") => EditorMode::Schematic,
        None if action.starts_with("pcbnew.") || open(EditorMode::Pcb) => EditorMode::Pcb,
        None => EditorMode::Schematic,
    };
    if !open(mode) {
        return match named {
            Some((_, name)) => bad(format!("RunAction: {name} is not open")),
            None => Err(Refusal(UNHANDLED, String::new())),
        };
    }
    if mode == EditorMode::Pcb && action.strip_prefix("pcbnew.Plan.").is_some_and(|a| PERSONS.contains(&a)) {
        return bad("approval is the person's: ask them to approve it in KiCad or in Backplane".into());
    }
    match (does(action, mode), named) {
        (Some(does), _) => Ok((mode, does)),
        (None, Some((_, name))) => bad(format!("RunAction: {name} has no action {action}")),
        (None, None) => Err(Refusal(UNHANDLED, String::new())),
    }
}

fn answer(request: IpcEnvelope, result: Result<(), Refusal>) {
    request.reply_ok(match result {
        Ok(()) => json!({"status": 0}),
        Err(Refusal(status, why)) => json!({"status": status, "error": why}),
    });
}

impl KicadBloodPane {
    pub(super) fn route_action(&mut self, request: IpcEnvelope, window: &mut Window, cx: &mut Context<Self>) {
        let IpcCommand::Raw { params, .. } = &request.command else { unreachable!() };
        let (action, frame) = (params["action"].as_str().unwrap_or_default(), params["frame"].as_u64().unwrap_or(0));
        let peers = self.other_panes();
        let open = |mode| self.sheets.contains_key(&mode) || peers.iter().any(|p| p.read(cx).sheets.contains_key(&mode));
        let (mode, does) = match choose(action, frame, open) {
            Ok(found) => found,
            Err(why) => return answer(request, Err(why)),
        };
        // The pane the person is in comes first, then one that shows this editor, then one that has it.
        let active = self.group.active.get();
        let rank = |pane: &Self, id: EntityId| {
            pane.sheets.contains_key(&mode).then(|| (pane.mode() == mode, id == active))
        };
        let own = rank(self, self.id());
        let best = peers.iter().filter_map(|p| Some((rank(p.read(cx), p.entity_id())?, p))).max_by_key(|(r, _)| *r);
        if let Some((theirs, peer)) = best && Some(theirs) > own {
            let peer = peer.clone();
            return window.defer(cx, move |window, cx| peer.update(cx, |p, cx| p.answer_action(request, mode, does, window, cx)));
        }
        self.answer_action(request, mode, does, window, cx);
    }

    fn answer_action(&mut self, request: IpcEnvelope, mode: EditorMode, does: Does, window: &mut Window, cx: &mut Context<Self>) {
        // It waited for its turn: the document may be gone.
        let busy = self.overlaid() || self.plan_hand.is_some() || self.filling
            || self.sheets.get(&mode).is_none_or(|s| s.tools.busy() || s.tools.turning().is_some());
        if busy {
            return answer(request, Err(Refusal(BUSY, "KiCad is busy and cannot respond to API requests right now".into())));
        }
        let pages = matches!(does, Does::Run(Command::Page(_)));
        if self.mode() != mode && !pages {
            self.enter(mode, cx);
        }
        match does {
            Does::Id(id) => self.act(UiAction::ExecuteCommand(id.into()), window, cx),
            Does::Run(Command::Page(to)) if to == self.mode() => {}
            Does::Run(command) => self.run(command, window, cx),
            Does::Unselect | Does::Dim => {
                let done = self.sheet().and_then(|sheet| {
                    if does == Does::Dim {
                        return sheet.highlight(None);
                    }
                    sheet.tools.selection.clear();
                    Ok(())
                });
                self.say(done);
                self.sync();
                cx.notify();
            }
        }
        answer(request, Ok(()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    const BOTH: fn(EditorMode) -> bool = |_| true;
    fn refused(action: &str, frame: u64, open: fn(EditorMode) -> bool) -> (u8, String) {
        let Refusal(status, why) = choose(action, frame, open).unwrap_err();
        (status, why)
    }

    #[test]
    fn a_request_goes_to_the_editor_kicad_would_give_it_to() {
        let undo = "common.Interactive.undo";
        let to = |action, frame, open| choose(action, frame, open).unwrap().0;
        assert_eq!(to(undo, 0, BOTH), EditorMode::Pcb);
        assert_eq!(to(undo, 0, |m| m == EditorMode::Schematic), EditorMode::Schematic);
        assert_eq!(to(undo, 2, BOTH), EditorMode::Schematic);
        assert_eq!(to(undo, 3, BOTH), EditorMode::Pcb);
        assert_eq!(to("eeschema.InspectionTool.runERC", 0, BOTH), EditorMode::Schematic);
        assert_eq!(to("pcbnew.DRCTool.runDRC", 0, BOTH), EditorMode::Pcb);
    }

    #[test]
    fn refusals_are_kicads() {
        let (undo, none): (_, fn(EditorMode) -> bool) = ("common.Interactive.undo", |_| false);
        assert_eq!(refused(undo, 3, none), (3, "RunAction: FT_PCB_EDITOR is not open".into()));
        assert_eq!(refused(undo, 2, none), (3, "RunAction: FT_SCHEMATIC_EDITOR is not open".into()));
        let only = "does not accept actions (only FT_PCB_EDITOR and FT_SCHEMATIC_EDITOR do)";
        assert_eq!(refused(undo, 5, BOTH), (3, format!("RunAction: FT_SYMBOL_EDITOR {only}")));
        assert_eq!(refused(undo, 42, BOTH), (3, format!("RunAction: frame 42 {only}")));
        assert_eq!(refused(undo, u64::MAX, BOTH), (3, format!("RunAction: frame -1 {only}")));
        assert_eq!(refused("pcbnew.No.such", 3, BOTH), (3, "RunAction: FT_PCB_EDITOR has no action pcbnew.No.such".into()));
        let erc = "eeschema.InspectionTool.runERC";
        assert_eq!(refused(erc, 3, BOTH), (3, format!("RunAction: FT_PCB_EDITOR has no action {erc}")));
        for (action, open) in [(undo, none), ("pcbnew.No.such", BOTH), ("", BOTH), (erc, |m| m == EditorMode::Pcb)] {
            assert_eq!(refused(action, 0, open), (5, String::new()), "{action}");
        }
        for action in PERSONS {
            for frame in [0, 3] {
                let (status, why) = refused(&format!("pcbnew.Plan.{action}"), frame, BOTH);
                assert_eq!(status, 3);
                assert_eq!(why, "approval is the person's: ask them to approve it in KiCad or in Backplane");
            }
        }
    }

    #[test]
    fn every_action_leads_somewhere_once() {
        for list in [COMMON, SCHEMATIC, BOARD] {
            let mut seen = HashSet::new();
            for (name, does) in list {
                assert!(seen.insert(name), "{name} twice");
                if let Does::Id(id) = does {
                    assert!(palette(id).is_some() || matches!(*id, "sch.hierarchy" | "sch.place_power"), "{id}");
                }
            }
        }
        assert!(BOARD.iter().all(|(n, _)| !PERSONS.iter().any(|p| n.strip_prefix("Plan.") == Some(p))));
    }

    /// Against the names in KiCad's own sources: `KICAD_SOURCE=… cargo test -- --ignored`.
    #[test]
    #[ignore = "needs KiCad's sources"]
    fn every_action_is_one_of_kicads() {
        let root = PathBuf::from(std::env::var("KICAD_SOURCE").unwrap());
        let text: String = ["common/tool/actions.cpp", "pcbnew/tools/pcb_actions.cpp", "eeschema/tools/sch_actions.cpp"]
            .map(|f| std::fs::read_to_string(root.join(f)).unwrap()).concat();
        for (family, list) in [("common", COMMON), ("eeschema", SCHEMATIC), ("pcbnew", BOARD)] {
            for (name, _) in list.iter().filter(|(n, _)| *n != "InteractiveSelection.ClearSelection") {
                assert!(text.contains(&format!("\"{family}.{name}\"")), "{family}.{name}");
            }
        }
    }
}
