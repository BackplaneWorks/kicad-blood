//! The editor's icons: SVGs from `assets/icons`, built into the program.
//!
//! GPUI draws an SVG as an alpha mask in one color, so the files use only black, and opacity for
//! their quieter parts. They are drawn on a 16-unit grid with strokes centred on half units, which
//! keeps edges sharp at 16 px.
//!
//! GPUI finds icons through the application's asset source. Our own program passes [`Assets`]; a
//! host with a source of its own calls [`load`] from it.

use std::borrow::Cow;

use gpui::{
    AnyView, App, AssetSource, Context, ElementId, SharedString, Stateful, Svg, Window, div,
    prelude::*, px, svg,
};

use crate::theme::Theme;

const FOLDER: &str = "kicad-icons/";

macro_rules! icons {
    ($($variant:ident = $file:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$variant,)*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $file,)*
                }
            }

            /// The asset path to give [`gpui::svg`].
            pub fn path(self) -> &'static str {
                match self {
                    $(Self::$variant => concat!("kicad-icons/", $file, ".svg"),)*
                }
            }

            pub fn bytes(self) -> &'static [u8] {
                match self {
                    $(Self::$variant => include_bytes!(concat!("../../assets/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    Agent = "agent",
    Align = "align",
    Angle45 = "angle-45",
    Angle90 = "angle-90",
    AngleFree = "angle-free",
    Annotate = "annotate",
    Arc = "arc",
    Array = "array",
    Barcode = "barcode",
    Point = "point",
    Bezier = "bezier",
    BoardOutline = "board-outline",
    Bom = "bom",
    Bus = "bus",
    BusEntry = "bus-entry",
    Camera = "camera",
    Check = "check",
    ChevronDown = "chevron-down",
    ChevronLeft = "chevron-left",
    ChevronRight = "chevron-right",
    ChevronUp = "chevron-up",
    Circle = "circle",
    Clock = "clock",
    Close = "close",
    Command = "command",
    Contrast = "contrast",
    Copy = "copy",
    Courtyard = "courtyard",
    CrossProbe = "cross-probe",
    CursorLive = "cursor-live",
    Cut = "cut",
    Delete = "delete",
    Dimension = "dimension",
    Distribute = "distribute",
    Drag = "drag",
    Drc = "drc",
    Duplicate = "duplicate",
    Erc = "erc",
    Error = "error",
    Excluded = "excluded",
    Ellipse = "ellipse",
    EllipseArc = "ellipse-arc",
    Export = "export",
    Eye = "eye",
    EyeOff = "eye-off",
    File = "file",
    Filter = "filter",
    Flip = "flip",
    FlipBoard = "flip-board",
    Floorplan = "floorplan",
    Folder = "folder",
    FootprintEditor = "footprint-editor",
    GlobalLabel = "global-label",
    Grid = "grid",
    GridDots = "grid-dots",
    GridOrigin = "grid-origin",
    Ground = "ground",
    Group = "group",
    Help = "help",
    HierLabel = "hier-label",
    Hierarchy = "hierarchy",
    HighlightNet = "highlight-net",
    Image = "image",
    Import = "import",
    Info = "info",
    Junction = "junction",
    Keepout = "keepout",
    Label = "label",
    LayerPair = "layer-pair",
    Layers = "layers",
    Lease = "lease",
    Library = "library",
    Light = "light",
    Line = "line",
    Link = "link",
    Lock = "lock",
    Material = "material",
    Measure = "measure",
    Menu = "menu",
    Merge = "merge",
    Minus = "minus",
    MirrorVertical = "mirror-vertical",
    Model3d = "model-3d",
    More = "more",
    Move = "move",
    NetClass = "net-class",
    NetInspector = "net-inspector",
    Nets = "nets",
    New = "new",
    NoConnect = "no-connect",
    Objects = "objects",
    Open = "open",
    Orbit = "orbit",
    Origin = "origin",
    Pad = "pad",
    PanelBottom = "panel-bottom",
    PanelLeft = "panel-left",
    PanelRight = "panel-right",
    Paste = "paste",
    Pcb = "pcb",
    People = "people",
    Person = "person",
    Pin = "pin",
    PlaceFootprint = "place-footprint",
    PlacePower = "place-power",
    PlaceSymbol = "place-symbol",
    Play = "play",
    Plot = "plot",
    Plug = "plug",
    PlugOff = "plug-off",
    Plus = "plus",
    Polar = "polar",
    Polygon = "polygon",
    Print = "print",
    Project = "project",
    Properties = "properties",
    PushShove = "push-shove",
    Ratsnest = "ratsnest",
    Rectangle = "rectangle",
    Redo = "redo",
    Redraw = "redraw",
    Refresh = "refresh",
    Replace = "replace",
    RotateCcw = "rotate-ccw",
    RotateCw = "rotate-cw",
    RouteDiffPair = "route-diff-pair",
    RouteTrack = "route-track",
    Rules = "rules",
    Save = "save",
    SaveAs = "save-as",
    Schematic = "schematic",
    Search = "search",
    Select = "select",
    SelectLasso = "select-lasso",
    Settings = "settings",
    Sheet = "sheet",
    SheetEnter = "sheet-enter",
    SheetLeave = "sheet-leave",
    SheetPin = "sheet-pin",
    Simulate = "simulate",
    SplitDown = "split-down",
    SplitRight = "split-right",
    Stackup = "stackup",
    Stop = "stop",
    Success = "success",
    SymbolEditor = "symbol-editor",
    Table = "table",
    Takeover = "takeover",
    Teardrop = "teardrop",
    Text = "text",
    TextBox = "text-box",
    Theme = "theme",
    TuneLength = "tune-length",
    Unconnected = "unconnected",
    Undo = "undo",
    Ungroup = "ungroup",
    UnitsMil = "units-mil",
    UnitsMm = "units-mm",
    Unlock = "unlock",
    UpdatePcb = "update-pcb",
    UpdateSchematic = "update-schematic",
    Via = "via",
    ViaStack = "via-stack",
    View3d = "view-3d",
    ViewBack = "view-back",
    ViewBottom = "view-bottom",
    ViewFront = "view-front",
    ViewIso = "view-iso",
    ViewLeft = "view-left",
    ViewRight = "view-right",
    ViewTop = "view-top",
    Warning = "warning",
    Wire = "wire",
    Zone = "zone",
    ZoneFill = "zone-fill",
    ZoomFit = "zoom-fit",
    ZoomIn = "zoom-in",
    ZoomOut = "zoom-out",
    ZoomSelection = "zoom-selection",
}

/// The bytes of one of our icons, or `None` for a path that is not ours.
pub fn load(path: &str) -> Option<Cow<'static, [u8]>> {
    let name = path.strip_prefix(FOLDER)?.strip_suffix(".svg")?;
    let icon = Icon::ALL.iter().find(|i| i.name() == name)?;
    Some(Cow::Borrowed(icon.bytes()))
}

/// Asset source of the standalone program.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(load(path))
    }

    fn list(&self, folder: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL.iter().map(|i| i.path()).filter(|p| p.starts_with(folder)).map(Into::into).collect())
    }
}

/// `icon` at 16 px. Give it a `text_color`: GPUI does not draw an SVG without one, and the color
/// of the element around it is not used.
pub fn icon(icon: Icon) -> Svg {
    svg().path(icon.path()).size(px(16.)).flex_none()
}

/// A square button showing only an icon. Its name and hotkey are in the tooltip. Add `on_click`.
pub fn icon_button(
    id: impl Into<ElementId>,
    image: Icon,
    label: impl Into<SharedString>,
    hotkey: impl Into<SharedString>,
    active: bool,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    let hover = theme.hover();
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .border_1()
        .border_color(if active { theme.accent() } else { gpui::rgba(0) })
        .when(active, |b| b.bg(theme.active()))
        .hover(move |s| s.bg(hover))
        .tooltip(tooltip(label, hotkey, theme))
        .child(icon(image).text_color(if active { theme.accent() } else { theme.text() }))
}

/// For `.tooltip(..)`: a name with its hotkey beside it. An empty hotkey is left out.
pub fn tooltip(
    label: impl Into<SharedString>,
    hotkey: impl Into<SharedString>,
    theme: &Theme,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (label, hotkey, theme) = (label.into(), hotkey.into(), *theme);
    move |_, cx| cx.new(|_| Tooltip { label: label.clone(), hotkey: hotkey.clone(), theme }).into()
}

struct Tooltip {
    label: SharedString,
    hotkey: SharedString,
    theme: Theme,
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .bg(t.raise())
            .border_1()
            .border_color(t.rule())
            .text_size(px(11.))
            .text_color(t.text())
            .child(self.label.clone())
            .when(!self.hotkey.is_empty(), |d| {
                d.child(div().px_1().border_1().border_color(t.rule()).text_color(t.dim()).child(self.hotkey.clone()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_has_an_icon_and_every_icon_loads() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icons");
        let files = std::fs::read_dir(folder).unwrap().count();
        assert_eq!(files, Icon::ALL.len());
        for icon in Icon::ALL {
            let svg = String::from_utf8(load(icon.path()).unwrap().into_owned()).unwrap();
            assert!(svg.contains(r#"viewBox="0 0 16 16""#), "{}", icon.name());
        }
        assert!(load("icons/other.svg").is_none());
    }
}
