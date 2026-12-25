//! KiCad's default hotkeys. Which command a key means depends on the editor (`B` draws a bus in a
//! schematic and fills zones on a board).
//! One departure: Ctrl+Shift+Z is redo in both editors, so a board's zone tool is on Shift+Z.
use crate::ui::EditorMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Schematic,
    Pcb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Cancel,
    Finish,
    StepBack,
    Delete,
    Move,
    Drag,
    /// A corner of a track at any angle.
    DragFree,
    Duplicate,
    Cut,
    Copy,
    CopyText,
    Paste,
    Rotate,
    RotateBack,
    /// To any angle, with the pointer or typed.
    RotateFreely,
    Flip,
    FlipVertical,
    Properties,
    Place,
    Wire,
    Bus,
    Label,
    GlobalLabel,
    HierLabel,
    ClassFlag,
    Sheet,
    SheetPin,
    AllSheetPins,
    /// Pins of a sheet with no label inside go away.
    CleanSheetPins,
    /// Pins of all sheets beside the labels inside.
    SyncSheetPins,
    NetClass,
    NextUnit,
    /// The slanted end of a wire on a bus.
    BusEntry,
    /// A net out of the bus selected, with its label.
    Unfold,
    SwapPlaces,
    SwapPins,
    SwapPinLabels,
    /// On each of the pins chosen: a wire, a cross or a label.
    OnPins(super::tools::Helper),
    SwapUnitLabels,
    ChangeText(super::tools::Becomes),
    Junction,
    NoConnect,
    Text,
    TextBox,
    Table,
    Barcode,
    Point,
    DrillMap,
    DrillChart,
    StackupTable,
    Picture,
    Route,
    RoutePair,
    TuneLength,
    TunePair,
    TuneSkew,
    Via,
    Posture,
    Zone,
    FillZones,
    RuleArea,
    Line,
    Measure,
    Dimension,
    Highlight,
    Find,
    FindNext,
    Replace,
    ChangeSymbol,
    UpdateSymbols,
    ChangeFootprint,
    UpdateFootprints,
    SelectAll,
    Undo,
    Redo,
    /// A file from the system's dialog, on every page.
    Open,
    Save,
    SaveAs,
    Fit,
    FitSelection,
    ZoomIn,
    ZoomOut,
    GridNext,
    GridPrevious,
    Units,
    ResetOrigin,
    PlanView,
    PlanCorridor,
    PlanPlane,
    FrontLayer,
    BackLayer,
    Page(EditorMode),
    UpdatePcb,
    UpdateSchematic,
    Palette,
    Print,
    Export,
    SelectGroup,
    SelectConnection,
    AddCorner,
    RemoveCorner,
    UnfillAll,
    MergeZones,
    CutZone,
    SimilarZone,
    CopyZone,
    SelectUnconnected,
    /// What was last drawn on a sheet, once more below it.
    RepeatLast,
    /// The fields of symbols where there is room for them.
    AutoplaceFields,
    GrabUnconnected,
    MoveEach,
    Skip,
    LayerToggle,
    BlindVia,
    MicroVia,
    ViaTo(super::pane::ViaSort),
    /// Microvia stacks: at the end of a track, placed, and out of what is selected.
    StackHere,
    StackPlace,
    StackFrom,
    MoveExactly,
    PositionRelative,
    CreateArray,
    ImportGraphics,
    SelectNet,
    DeselectNet,
    Unroute,
    DeleteFull,
    ToggleLock,
    Lock,
    Unlock,
    WidthNext,
    WidthPrevious,
    ViaNext,
    ViaPrevious,
    LayerNext,
    LayerPrevious,
    /// The same document again in a new pane.
    SplitRight,
    SplitDown,
    /// The schematic, the board or the 3D view in a new pane.
    Beside(EditorMode),
    ClosePane,
    NextPane,
    NextTab,
    PreviousTab,
    CloseTab,
    /// The host opens its comment window, see `pane::comment`.
    Comment,
}
impl Command {
    /// These work on every page.
    pub fn of_panes(self) -> bool {
        use Command::*;
        matches!(self, Open | SplitRight | SplitDown | Beside(_) | ClosePane | NextPane | NextTab | PreviousTab | CloseTab)
    }
}

/// `key` is GPUI's lower-case key name; `cmd` is Ctrl, or Command on a Mac.
pub fn command(kind: Kind, key: &str, cmd: bool, shift: bool, alt: bool) -> Option<Command> {
    use Command::*;
    use Kind::*;
    Some(match (cmd, shift, alt, key) {
        (false, false, false, "escape") => Cancel,
        (false, false, false, "enter" | "end") => Finish,
        (false, false, false, "backspace") => StepBack,
        (false, false, false, "tab") if kind == Pcb => Skip,
        (false, false, false, "delete") => Delete,
        (false, false, false, "m") => Move,
        (false, false, false, "g") if kind == Schematic => Drag,
        (false, false, false, "d") if kind == Pcb => Drag,
        (false, false, false, "g") if kind == Pcb => DragFree,
        (true, false, false, "d") => Duplicate,
        (true, false, false, "x") => Cut,
        (true, false, false, "c") => Copy,
        (true, true, false, "c") if matches!(kind, Schematic | Pcb) => CopyText,
        (true, false, false, "v") => Paste,
        (false, false, false, "r") => Rotate,
        (false, true, false, "r") => RotateBack,
        (true, false, false, "r") if kind == Pcb && !cfg!(target_os = "macos") => RotateFreely,
        (false, false, true, "r") if kind == Pcb && cfg!(target_os = "macos") => RotateFreely,
        (false, false, false, "x") if kind == Schematic => Flip,
        (false, false, false, "y") if kind == Schematic => FlipVertical,
        (false, false, false, "f") if kind == Pcb => Flip,
        (false, false, false, "e") => Properties,
        (false, false, false, "a") => Place,
        (false, false, false, "w") if kind == Schematic => Wire,
        (false, false, false, "b") if kind == Schematic => Bus,
        (false, false, false, "l") if kind == Schematic => Label,
        (true, false, false, "l") if kind == Schematic => GlobalLabel,
        (false, false, false, "h") if kind == Schematic => HierLabel,
        (false, false, false, "s") if kind == Schematic => Sheet,
        (false, false, false, "j") if kind == Schematic => Junction,
        (false, false, false, "q") if kind == Schematic => NoConnect,
        (false, false, false, "t") if kind == Schematic => Text,
        (true, true, false, "t") if kind == Pcb => Text,
        (false, false, false, "x") if kind == Pcb => Route,
        (false, false, false, "6") if kind == Pcb => RoutePair,
        (false, false, false, "7") if kind == Pcb => TuneLength,
        (false, false, false, "8") if kind == Pcb => TunePair,
        (false, false, false, "9") if kind == Pcb => TuneSkew,
        (false, false, false, "v") if kind == Pcb => LayerToggle,
        (false, true, true, "v") if kind == Pcb => BlindVia,
        (true, true, false, "v") if kind == Pcb => StackHere,
        (false, true, false, ",") | (false, _, false, "<") if kind == Pcb => ViaTo(super::pane::ViaSort::Through),
        (false, true, true, ",") | (false, _, true, "<") if kind == Pcb => ViaTo(super::pane::ViaSort::Blind),
        (true, true, false, "x") if kind == Pcb => Via,
        (false, _, false, "/") => Posture,
        (false, true, false, "z") if kind == Pcb => Zone,
        (true, true, false, "k") if matches!(kind, Schematic | Pcb) => RuleArea,
        (false, false, false, "b") if kind == Pcb => FillZones,
        (true, true, false, "l") => Line,
        (true, true, false, "m") => Measure,
        (true, true, false, "h") if kind == Pcb => Dimension,
        (false, false, false, "`") => Highlight,
        // Shift is how some keyboards type it.
        (false, _, false, ";") => Comment,
        (true, false, false, "f") => Find,
        (false, false, false, "f3") => FindNext,
        (true, false, true, "f") if kind == Schematic => Replace,
        (true, false, false, "a") => SelectAll,
        (true, false, false, "z") => Undo,
        (true, false, false, "y") => Redo,
        (true, true, false, "z") => Redo,
        (true, false, false, "o") => Open,
        (true, false, false, "s") => Save,
        (true, true, false, "s") => SaveAs,
        (false, false, false, "home") | (true, false, false, "0") => Fit,
        (true, false, false, "home") => FitSelection,
        // As KiCad has it on Macs, which have no Insert key.
        (false, false, false, "f1") if kind == Schematic && cfg!(target_os = "macos") => RepeatLast,
        (false, _, false, "f1") | (true, _, false, "=" | "+") => ZoomIn,
        (false, false, false, "f2") | (true, false, false, "-") => ZoomOut,
        (false, false, false, "n") => GridNext,
        (false, true, false, "n") => GridPrevious,
        (true, false, false, "u") => Units,
        (false, false, false, "space") => ResetOrigin,
        (true, true, false, "r") if kind == Pcb => PlanView,
        (true, true, false, "b") if kind == Pcb => PlanCorridor,
        (true, true, false, "n") if kind == Pcb => PlanPlane,
        (false, false, false, "u") if kind == Pcb => SelectConnection,
        (true, false, false, "b") if kind == Pcb => UnfillAll,
        (false, true, false, "c") if kind == Pcb => CutZone,
        (true, true, false, ".") | (true, _, false, ">") if kind == Pcb => SimilarZone,
        (false, false, false, "insert") if kind == Pcb => AddCorner,
        (false, false, false, "insert") if kind == Schematic => RepeatLast,
        (false, true, false, "insert") if kind == Pcb => RemoveCorner,
        (false, false, false, "o") if kind == Pcb => SelectUnconnected,
        (false, false, false, "o") if kind == Schematic => AutoplaceFields,
        (false, false, false, "z") if kind == Schematic => BusEntry,
        (false, false, false, "c") if kind == Schematic => Unfold,
        (false, false, true, "s") if kind == Schematic => SwapPlaces,
        (false, true, false, "o") if kind == Pcb => GrabUnconnected,
        (true, false, false, "m") if kind == Pcb => MoveEach,
        (false, true, false, "m") if kind == Pcb => MoveExactly,
        (false, true, false, "p") if kind == Pcb => PositionRelative,
        (true, false, false, "t") if kind == Pcb => CreateArray,
        (true, true, false, "f") if matches!(kind, Pcb | Schematic) => ImportGraphics,
        (false, true, false, "delete") if kind == Pcb => DeleteFull,
        (false, false, false, "l") if kind == Pcb => ToggleLock,
        (false, false, false, "w") if kind == Pcb => WidthNext,
        (false, true, false, "w") if kind == Pcb => WidthPrevious,
        (false, false, false, "'") if kind == Pcb => ViaNext,
        (false, false, false, "\\") if kind == Pcb => ViaPrevious,
        (false, _, false, "+") | (false, true, false, "=") if kind == Pcb => LayerNext,
        (false, false, false, "-") if kind == Pcb => LayerPrevious,
        (false, false, false, "pageup") if kind == Pcb => FrontLayer,
        (false, false, false, "pagedown") if kind == Pcb => BackLayer,
        (false, false, true, "0") => Page(EditorMode::Project),
        (false, false, true, "1") => Page(EditorMode::Schematic),
        (false, false, true, "2") => Page(EditorMode::Pcb),
        (false, false, true, "3") => Page(EditorMode::Viewer3D),
        (false, false, true, "4") => Page(EditorMode::Symbol),
        (false, false, true, "5") => Page(EditorMode::Footprint),
        (false, false, false, "f8") => UpdatePcb,
        (true, false, false, "k") | (true, true, false, "p") => Palette,
        (true, false, false, "p") if matches!(kind, Pcb | Schematic) => Print,
        (true, false, false, "e") => Export,
        (true, false, false, "\\") => SplitRight,
        (true, true, false, "\\" | "|") | (true, _, false, "|") => SplitDown,
        (true, true, false, "w") => ClosePane,
        (true, false, false, "w") => CloseTab,
        (false, false, false, "f6") => NextPane,
        (true, false, false, "tab") => NextTab,
        (true, true, false, "tab") => PreviousTab,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_follow_the_editor() {
        let at = |kind, key| command(kind, key, false, false, false);
        assert_eq!(at(Kind::Schematic, "b"), Some(Command::Bus));
        assert_eq!(at(Kind::Pcb, "b"), Some(Command::FillZones));
        assert_eq!(at(Kind::Schematic, "x"), Some(Command::Flip));
        assert_eq!(at(Kind::Pcb, "x"), Some(Command::Route));
        assert_eq!(at(Kind::Pcb, "6"), Some(Command::RoutePair));
        assert_eq!(at(Kind::Pcb, "w"), Some(Command::WidthNext));
        assert_eq!(at(Kind::Pcb, "l"), Some(Command::ToggleLock));
        assert_eq!(at(Kind::Schematic, "l"), Some(Command::Label));
        assert_eq!(at(Kind::Schematic, "u"), None);
        // One zooms, the other changes the layer.
        assert_eq!(command(Kind::Pcb, "-", true, false, false), Some(Command::ZoomOut));
        assert_eq!(at(Kind::Pcb, "-"), Some(Command::LayerPrevious));
        assert_eq!(command(Kind::Pcb, "z", false, true, false), Some(Command::Zone));
        assert_eq!(command(Kind::Pcb, "z", true, true, false), Some(Command::Redo));
        assert_eq!(command(Kind::Schematic, "z", true, true, false), Some(Command::Redo));
    }
}
