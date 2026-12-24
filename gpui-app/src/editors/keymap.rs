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
    Duplicate,
    Cut,
    Copy,
    Paste,
    Rotate,
    RotateBack,
    Flip,
    FlipVertical,
    Properties,
    Place,
    Wire,
    Bus,
    Label,
    GlobalLabel,
    HierLabel,
    Junction,
    NoConnect,
    Text,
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
    Palette,
    Export,
    SelectGroup,
    SelectConnection,
    AddCorner,
    RemoveCorner,
    UnfillAll,
    SelectUnconnected,
    MoveExactly,
    PositionRelative,
    CreateArray,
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
}

/// `key` is GPUI's lower-case key name; `cmd` is Ctrl, or Command on a Mac.
pub fn command(kind: Kind, key: &str, cmd: bool, shift: bool, alt: bool) -> Option<Command> {
    use Command::*;
    use Kind::*;
    Some(match (cmd, shift, alt, key) {
        (false, false, false, "escape") => Cancel,
        (false, false, false, "enter" | "end") => Finish,
        (false, false, false, "backspace") => StepBack,
        (false, false, false, "delete") => Delete,
        (false, false, false, "m") => Move,
        (false, false, false, "g") if kind == Schematic => Drag,
        (false, false, false, "d") if kind == Pcb => Drag,
        (true, false, false, "d") => Duplicate,
        (true, false, false, "x") => Cut,
        (true, false, false, "c") => Copy,
        (true, false, false, "v") => Paste,
        (false, false, false, "r") => Rotate,
        (false, true, false, "r") => RotateBack,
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
        (false, false, false, "j") if kind == Schematic => Junction,
        (false, false, false, "q") if kind == Schematic => NoConnect,
        (false, false, false, "t") if kind == Schematic => Text,
        (true, true, false, "t") if kind == Pcb => Text,
        (false, false, false, "x") if kind == Pcb => Route,
        (false, false, false, "6") if kind == Pcb => RoutePair,
        (false, false, false, "7") if kind == Pcb => TuneLength,
        (false, false, false, "8") if kind == Pcb => TunePair,
        (false, false, false, "9") if kind == Pcb => TuneSkew,
        (false, false, false, "v") if kind == Pcb => Via,
        (true, true, false, "x") if kind == Pcb => Via,
        (false, _, false, "/") => Posture,
        (false, true, false, "z") if kind == Pcb => Zone,
        (true, true, false, "k") if kind == Pcb => RuleArea,
        (false, false, false, "b") if kind == Pcb => FillZones,
        (true, true, false, "l") => Line,
        (true, true, false, "m") => Measure,
        (false, false, false, "`") => Highlight,
        (true, false, false, "f") => Find,
        (false, false, false, "f3") => FindNext,
        (true, false, true, "f") if kind == Schematic => Replace,
        (true, false, false, "a") => SelectAll,
        (true, false, false, "z") => Undo,
        (true, false, false, "y") => Redo,
        (true, true, false, "z") => Redo,
        (true, false, false, "s") => Save,
        (true, true, false, "s") => SaveAs,
        (false, false, false, "home") | (true, false, false, "0") => Fit,
        (true, false, false, "home") => FitSelection,
        (false, _, false, "f1") | (true, _, false, "=" | "+") => ZoomIn,
        (false, false, false, "f2") | (true, false, false, "-") => ZoomOut,
        (false, false, false, "n") => GridNext,
        (false, true, false, "n") => GridPrevious,
        (true, false, false, "u") => Units,
        (false, false, false, "space") => ResetOrigin,
        (true, true, false, "r") if kind == Pcb => PlanView,
        (true, true, false, "b") if kind == Pcb => PlanCorridor,
        (true, true, false, "n") if kind == Pcb => PlanPlane,
        (false, false, false, "g") if kind == Pcb => SelectGroup,
        (false, false, false, "u") if kind == Pcb => SelectConnection,
        (true, false, false, "b") if kind == Pcb => UnfillAll,
        (false, false, false, "insert") if kind == Pcb => AddCorner,
        (false, true, false, "insert") if kind == Pcb => RemoveCorner,
        (false, false, false, "o") if kind == Pcb => SelectUnconnected,
        (false, true, false, "m") if kind == Pcb => MoveExactly,
        (false, true, false, "p") if kind == Pcb => PositionRelative,
        (true, false, false, "t") if kind == Pcb => CreateArray,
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
        (true, false, false, "e") => Export,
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
