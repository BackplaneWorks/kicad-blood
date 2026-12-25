//! Interactive tools as a state machine. Pointer and key input goes in, `Edit`s for the engine
//! and a preview for the canvas come out. Nothing here touches a document: hits and marquee
//! contents come through `Picker`, and an edit is only emitted once the person commits it.
use super::corners::{Figure, Grip, Left, Oval, spread};
use crate::engine::{Dragged, Drawn, Held, PinSpot, Pulled, Swing, dimensions::{self, Dimension, Kind}};
use crate::canvas::{Item, Rect, Scene, Shape, XY};
use crate::editors::pair::{self, PairLead, PairLeg, PairSizes, PairStart, Two};
use crate::editors::rotation::{self, Rotation, Twist};
use crate::editors::tune::{TuneSpec, Tuned};
use crate::editors::via_stacks::Stack;
use crate::engine::via_stacks::Footing;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

/// What stands for a layer when something is drawn on a sheet.
pub const NOTES: &str = "Notes";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelKind {
    Local,
    Global,
    Hier,
    /// Puts its net into a class.
    Flag,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Leg {
    pub layer: String,
    pub points: Vec<XY>,
}

/// A via that does not go all the way through, with the layers at its ends and its own size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub ends: [String; 2],
    /// Drilled by a laser. Otherwise it is blind or buried by where it ends.
    #[serde(default)]
    pub micro: bool,
    pub size: f64,
    pub drill: f64,
    /// A microvia stack takes its place.
    #[serde(default)]
    pub stack: Option<Box<Stack>>,
}

/// One trace of a pair: its runs and the vias between them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Half {
    pub legs: Vec<Leg>,
    #[serde(default)]
    pub vias: Vec<XY>,
    /// For each via that does not go all the way through, what it is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Option<Span>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Graphic {
    Line(XY, XY),
    Rect(XY, XY),
    Circle(XY, f64),
    /// Start, a point on the way, end.
    Arc(XY, XY, XY),
    /// Start, its handle, the handle of the end, end.
    Curve([XY; 4]),
    Ellipse(Oval),
    Poly(Vec<XY>),
    FilledPoly(Vec<XY>),
}

/// Which way a schematic item is mirrored on itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mirror {
    #[default]
    Horizontal,
    Vertical,
}

/// What a rule area keeps out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keepout {
    pub tracks: bool,
    pub vias: bool,
    pub pads: bool,
    pub copper: bool,
    pub footprints: bool,
}
impl Default for Keepout {
    fn default() -> Self {
        Self { tracks: true, vias: true, pads: true, copper: true, footprints: false }
    }
}

/// A new zone's settings, starting from KiCad's defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoneSpec {
    pub net: String,
    pub name: String,
    /// Further layers it covers.
    pub layers: Vec<String>,
    pub priority: u32,
    pub clearance: f64,
    pub min_thickness: f64,
    pub thermal_gap: f64,
    pub thermal_bridge: f64,
    /// Pads join it without thermal spokes.
    pub solid: bool,
    /// A rule area instead of copper.
    pub keepout: Option<Keepout>,
}
impl Default for ZoneSpec {
    fn default() -> Self {
        Self {
            net: String::new(),
            name: String::new(),
            layers: vec![],
            priority: 0,
            clearance: 0.5,
            min_thickness: 0.25,
            thermal_gap: 0.5,
            thermal_bridge: 0.5,
            solid: false,
            keepout: None,
        }
    }
}

/// From where an item is: first moved, then turned counterclockwise about a point, or without one
/// about its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Place {
    pub delta: XY,
    pub degrees: f64,
    pub about: Option<XY>,
}

/// What is done to drawings, with lengths in mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mend {
    /// Corners of outlines and zones go that are this near to the line without them.
    Simplify { tolerance: f64 },
    /// Ends of lines, arcs and curves less than this apart are made to meet.
    Heal { tolerance: f64 },
}

/// What drawings, tracks and zones are made into.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    /// Filled, or with `line` drawn as wide as the original.
    Polygon {
        #[serde(default)]
        line: bool,
        /// Drawn this wide instead, in mm.
        #[serde(default)]
        width: Option<f64>,
    },
    Zone {
        #[serde(default)]
        spec: ZoneSpec,
    },
    Lines,
    Tracks,
    /// One line, track or arc: a bent one, or the other kind of arc.
    Arc,
}

/// What becomes of the corners of lines, in mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    /// An arc. The only one for tracks.
    Fillet { radius: f64 },
    /// A straight piece from as far along one line as along the other.
    Chamfer { setback: f64 },
    /// Room for a cutter of this radius, with a slot where the corner is narrower than it.
    Dogbone { radius: f64 },
    /// Two lines are drawn on until they meet.
    Extend,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Together {
    Merge,
    /// The largest without the others.
    Subtract,
    Intersect,
}

/// What a new symbol's number has to fit in with.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Numbers {
    /// The references that the project has.
    pub taken: Vec<String>,
    /// Placed `(reference, lib_id, value, unit)` slots across the project, so a copied unit of a
    /// multi-unit part can fill an incomplete package as KiCad does.
    #[serde(default)]
    pub parts: Vec<(String, String, String, u32)>,
    /// The copies of the sheet by KiCad's paths, each with the number that new ones come after.
    pub copies: Vec<(String, u64)>,
    /// Those numbers are by the page: a copied part begins there too, not at its own number.
    pub by_page: bool,
    /// The copies tell their parts apart by a suffix, and share the number.
    pub shared: bool,
}

/// Which of a library's ways a new symbol is.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Part {
    /// From 1 on; 0 is the first too.
    pub unit: u32,
    /// Instead of the library's own, when there is one.
    pub footprint: String,
}

/// One undoable change, in mm and KiCad degrees (counter-clockwise positive).
/// Over IPC an edit is `{"op": "move", "ids": [7], "delta": [1, 0]}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Edit {
    Move { ids: Vec<u64>, delta: XY },
    /// Drag a track, a via or several tracks of a board from one point to another with what is
    /// joined to them; `free` at any angle.
    DragTrack { ids: Vec<u64>, from: XY, to: XY, #[serde(default)] way: Way, #[serde(default)] free: bool, #[serde(default)] alone: bool },
    /// Move, keeping attached wires or tracks connected.
    Drag { ids: Vec<u64>, delta: XY },
    /// The same for what turns on the way, on sheets only: it is moved by `delta`, but its wires go to where its
    /// pins are once it is mirrored left to right, if `over`, and turned by `turn` about `about` + `delta`.
    /// Edits that do so to all that came along follow this one.
    DragTurned { ids: Vec<u64>, delta: XY, about: XY, over: bool, turn: f64 },
    Rotate { ids: Vec<u64>, center: XY, degrees: f64 },
    /// PCB: to the other side. Schematic: mirror left to right.
    Flip {
        ids: Vec<u64>,
        center: XY,
        /// Schematics only: boards flip left to right.
        #[serde(default)]
        mirror: Mirror,
    },
    Delete { ids: Vec<u64> },
    Duplicate {
        ids: Vec<u64>,
        delta: XY,
        /// Without it symbols lose their numbers.
        #[serde(default)]
        numbers: Option<Numbers>,
    },
    /// What KiCad or this editor copied, moved from `from` to `to`.
    Paste {
        text: String,
        from: XY,
        to: XY,
        /// Without it pasted symbols lose their numbers.
        #[serde(default)]
        numbers: Option<Numbers>,
    },
    PlaceSymbol {
        lib_id: String,
        at: XY,
        angle: f64,
        /// Without it the symbol is `R?`.
        #[serde(default)]
        numbers: Option<Numbers>,
        #[serde(default)]
        part: Part,
    },
    /// Another unit of the part that `like` is one of, with the same number and fields.
    /// `over` turns it over from left to right after the angle, as a sheet file says it.
    PlaceUnit { like: u64, unit: u32, at: XY, angle: f64, over: bool },
    /// The fields of these symbols where there is room for them.
    Autoplace { ids: Vec<u64> },
    /// The box of another sheet. Its page is one that is not among `pages`.
    Sheet {
        at: XY,
        size: XY,
        name: String,
        file: String,
        #[serde(default)]
        pages: Vec<String>,
    },
    /// A pin on the nearest edge of the sheet at `at`.
    SheetPin { at: XY, name: String, shape: String },
    /// These pins of a sheet go away.
    DropPins { id: u64, names: Vec<String> },
    /// Pins for these labels and shapes, lined up on a sheet's sides.
    SheetPins { id: u64, labels: Vec<(String, String)> },
    /// Pads, drawing and what else is taken of these parts, or of all, as in their libraries now. `to`: as in
    /// this other footprint, on the nets their pads have.
    RenewFootprints { ids: Vec<u64>, to: Option<String>, how: crate::engine::Taking },
    PlaceFootprint { lib_id: String, at: XY, angle: f64 },
    Wire { points: Vec<XY>, bus: bool },
    Junction { at: XY },
    NoConnect { at: XY },
    Label {
        at: XY,
        text: String,
        kind: LabelKind,
        /// Where it points: 0 right, 90 up.
        #[serde(default)]
        turn: f64,
        /// The direction of a hierarchical one, `input` when it is empty.
        #[serde(default)]
        shape: String,
    },
    /// The short slanted line that joins a wire to a bus.
    BusEntry { at: XY, size: XY },
    /// An entry on a bus with a wire and the label of one of its nets.
    Unfold { at: XY, size: XY, net: String, label: XY, turn: f64, points: Vec<XY> },
    /// Labels, class flags and texts as another kind of these. A text box's label starts on `grid`.
    ChangeText { ids: Vec<u64>, to: Becomes, grid: f64 },
    /// Items in each other's places, in this order.
    SwapPlaces { ids: Vec<u64> },
    /// Pins of a symbol, by their numbers, each in the place of the next and the last in that of the first.
    SwapPins { id: u64, pins: Vec<String> },
    /// The same on each of these ends.
    PutOn { spots: Vec<PinSpot>, what: PutOn },
    /// The labels of each row take the names of those before them.
    SwapLabels { rows: Vec<Vec<u64>> },
    Route {
        legs: Vec<Leg>,
        vias: Vec<XY>,
        /// For each via that does not go all the way through what it is; `None` for the others.
        #[serde(default)]
        spans: Vec<Option<Span>>,
        width: f64,
        via_size: f64,
        via_drill: f64,
        /// Push other tracks and vias aside where they are in the way.
        #[serde(default)]
        shove: bool,
        #[serde(default)]
        keep_loops: bool,
    },
    /// Zones without their copper. Boards only.
    Unfill { ids: Vec<u64> },
    /// One track in two, at the place on it nearest to `at` or, with `grid`, where a line of the
    /// grid through that point crosses it. Boards only.
    BreakTrack {
        id: u64,
        at: XY,
        #[serde(default)]
        grid: Option<XY>,
    },
    /// Wires, buses or drawn lines in two: one at the place on it nearest to `at`, several each
    /// at the middle. That place on the first is moved to `to`, on the others as far. Both halves
    /// go along, or with `slice` only the one from the start. Sheets only.
    /// `more` are further corners that the second half gets, on the others as far from their place.
    BreakWires {
        ids: Vec<u64>,
        at: XY,
        to: XY,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        more: Vec<XY>,
        #[serde(default)]
        slice: bool,
    },
    /// Where these lines, or tracks, end in the same place. Boards only.
    CutCorners { ids: Vec<u64>, how: Corner },
    /// Drawn outlines, rectangles and circles as one. Boards only.
    PutTogether { ids: Vec<u64>, how: Together },
    /// What is drawn as something else, on this layer, instead of the originals unless `keep`.
    /// Boards only.
    Convert {
        ids: Vec<u64>,
        to: Form,
        layer: String,
        #[serde(default)]
        keep: bool,
        /// Polygons and zones only: around all of it and its line widths, with this gap in mm.
        #[serde(default)]
        around: Option<f64>,
    },
    /// Outlines with fewer corners, lines whose ends meet, or outlines around. Boards only.
    Mend { ids: Vec<u64>, how: Mend },
    /// New drawings around `ids`, as they go into the file, and which of these go.
    Outset { ids: Vec<u64>, made: Vec<String>, gone: Vec<u64> },
    /// A microvia stack on `net`, or one instead of the stack with the UUID `was`, whose items are `ids`.
    Stack {
        stack: Stack,
        net: String,
        #[serde(default)]
        was: Option<String>,
        #[serde(default)]
        ids: Vec<u64>,
    },
    /// These micro vias and the tracks between them become a stack.
    StackFrom { ids: Vec<u64> },
    /// Zones that touch, as one in the place of the first. Boards only.
    MergeZones { ids: Vec<u64> },
    /// A zone without what is inside these points. It may fall in pieces. Boards only.
    CutZone { id: u64, points: Vec<XY> },
    /// A second zone with this one's settings, unfilled: moved, with another outline, or on
    /// another layer. Boards only.
    CopyZone {
        id: u64,
        #[serde(default)]
        delta: XY,
        #[serde(default)]
        points: Option<Vec<XY>>,
        #[serde(default)]
        layer: Option<String>,
    },
    /// Deletes the first and gives the others new ends.
    /// Drawings that are nothing, doubles, rectangles and the outline; `ids` are those it changes.
    TidyDrawings { ids: Vec<u64>, how: crate::engine::tidy_drawings::Tidying },
    CleanUp { gone: Vec<u64>, grown: Vec<(u64, [XY; 2])> },
    Dimension { layer: String, shape: Box<Dimension> },
    /// Other points for a zone or a drawing, and with `also` a second one like it. Boards only.
    Redraw {
        id: u64,
        figure: Figure,
        #[serde(default)]
        also: Option<Figure>,
    },
    /// Another course for one straight track, from its start to its end.
    Reshape { id: u64, points: Vec<XY> },
    /// The same for the two halves of a pair, which stay side by side.
    ReshapePair { ids: Two<u64>, points: Two<Vec<XY>> },
    /// Both traces of a differential pair, the positive one first.
    RoutePair { halves: Two<Half>, width: f64, via_size: f64, via_drill: f64, shove: bool, #[serde(default)] keep_loops: bool },
    Zone {
        layer: String,
        points: Vec<XY>,
        #[serde(default)]
        spec: ZoneSpec,
    },
    Graphic { layer: String, width: f64, shape: Graphic },
    Text {
        layer: String,
        at: XY,
        text: String,
        height: f64,
        /// How thick its lines are; by its height when left out.
        #[serde(default)]
        pen: Option<f64>,
    },
    /// A new text box, table or barcode between two corners. Boards only.
    Plate {
        layer: String,
        what: Plate,
        ends: [XY; 2],
        text: String,
        height: f64,
        pen: f64,
        width: f64,
        /// Columns and rows of a table.
        cells: [usize; 2],
    },
    SetProperty { id: u64, key: String, value: String },
    /// Several at once, in one step of the history: item, setting, value. Boards only.
    SetProperties { changes: Vec<(u64, String, String)> },
    /// Teardrop settings of vias, and of pads by their footprint and place in it. A refill makes the
    /// copper. Boards only.
    Teardrops { sites: Vec<(u64, Option<usize>)>, change: crate::engine::teardrops::Change },
    /// One pad of a footprint, by its place in it, and with `push` the pads like it. Boards only.
    Pad {
        id: u64,
        pad: usize,
        to: Box<crate::engine::pads::Look>,
        #[serde(default)]
        push: Option<crate::engine::pads::Push>,
    },
    /// What is on a layer goes to another, by name. Boards only; footprints stay.
    SwapLayers { to: std::collections::BTreeMap<String, String> },
    /// Items put elsewhere, and copies of items, all in one step. The copies' references go on
    /// from those of the board when `renumber`. Boards only.
    Arrange {
        moves: Vec<(u64, Place)>,
        #[serde(default)]
        copies: Vec<(u64, Place)>,
        #[serde(default)]
        renumber: bool,
    },
    Annotate,
    FillZones,
    UpdateFromSchematic { path: std::path::PathBuf },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphicKind {
    Line,
    Rect,
    Circle,
    Arc,
    Curve,
    Ellipse,
    EllipseArc,
    Poly,
}

/// What a click on the free end of something on a sheet begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Starts {
    Wire,
    Bus,
    Line,
}

/// What a Pin Helper puts on each pin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PutOn {
    /// Wires whose other ends are moved by `delta` from one step of the grid off the pins.
    Wires { delta: XY, step: f64 },
    NoConnects,
    Labels(LabelKind),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Helper {
    Wires,
    NoConnects,
    Labels(LabelKind),
}

/// What a label or text on a sheet can be changed to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Becomes {
    Label(LabelKind),
    Text,
    TextBox,
}
/// The size of a bus entry: right and down, and a quarter turn on for each 90 degrees.
pub fn bus_entry(turn: f64) -> XY {
    match (turn / 90.).round().rem_euclid(4.) as i64 {
        1 => [2.54, -2.54],
        2 => [-2.54, -2.54],
        3 => [-2.54, 2.54],
        _ => [2.54, 2.54],
    }
}
/// How large a new point is, in mm, as in KiCad.
pub const POINT: f64 = 1.;

/// What holds text on a board, besides a text by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plate {
    TextBox,
    Table,
    Barcode,
    /// A mark to snap to, which is never made.
    Point,
}
/// The columns and rows of a table drawn between two points and its far corner, by KiCad's rule:
/// room for fifteen letters in a column and three lines in a row, on the grid.
pub fn table_between(a: XY, b: XY, height: f64, grid: f64) -> ([XY; 2], [usize; 2]) {
    let [x, y, r, d] = normal(a, b);
    let fit = |whole: f64, one: f64| ((whole / one + 1e-9) as usize).clamp(1, 100);
    let [across, down] = [fit(r - x, height * 15.), fit(d - y, height * 3.)];
    let on_grid = |v: f64, least: f64| {
        let v = v.max(least);
        if grid > 0. { ((v / grid + 1e-9).round() * grid).max(grid) } else { v }
    };
    let cell = [on_grid((r - x) / across as f64, height * 5.), on_grid((d - y) / down as f64, height * 3.)];
    ([[x, y], [x + cell[0] * across as f64, y + cell[1] * down as f64]], [across, down])
}
/// How wide and high a new barcode is, as in KiCad.
const BARCODE: f64 = 40.;

/// The tool in hand.
#[derive(Clone, Debug, PartialEq)]
pub enum Mode {
    Select,
    Wire { bus: bool },
    Route,
    /// A differential pair.
    Pair,
    /// Making a net longer.
    Tune,
    Via,
    /// A microvia stack.
    Stack(Box<Stack>),
    Zone,
    /// The outline of a cutout in a zone, or of another zone with its settings.
    ZoneFrom { id: u64, cut: bool },
    Graphic(GraphicKind),
    Text(String),
    /// With its text, which a table only keeps for the others.
    Plate(Plate, String),
    Label { text: String, kind: LabelKind },
    BusEntry,
    /// A wire out of the bus at `at` for one of its nets, whose label goes where the first click is.
    Unfold { net: String, at: XY, label: Option<XY> },
    Sheet { name: String, file: String },
    /// The pins still to be placed on a sheet, with their shapes.
    SheetPin { left: Vec<(String, String)> },
    /// The hierarchical labels still to be placed in a sheet, for pins that it has.
    Inside { left: Vec<(String, String)> },
    Junction,
    NoConnect,
    PlaceSymbol(String),
    /// The next unit of a part just placed. `then` is the symbol to go on with after the last.
    PlaceUnit { like: u64, unit: u32, then: Option<(String, Part)> },
    PlaceFootprint(String),
    Measure,
    Dimension(Kind),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
}

/// What a track being drawn does about what is in its way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    #[default]
    Walk,
    Shove,
    /// Goes where it is drawn. The rules check finds the rest.
    Free,
}

/// Where a route is taken up. A size is `None` when the project does not give one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub net: String,
    pub at: XY,
    pub layer: String,
    pub width: Option<f64>,
    pub via_size: Option<f64>,
    pub via_drill: Option<f64>,
    /// Size and hole of a micro via.
    pub micro: Option<(f64, f64)>,
}

/// A track that gives way to the one being drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Pushed {
    pub layer: String,
    pub from: XY,
    /// A point between them on a curved one.
    pub mid: Option<XY>,
    pub to: XY,
    pub width: f64,
}

/// The way from a route's last corner towards the cursor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lead {
    /// The corners after the last one, ending at the cursor or the copper it was pulled onto.
    pub points: Vec<XY>,
    pub clear: bool,
    /// It ends on copper of its own net.
    pub joined: bool,
    pub pushed: Vec<Pushed>,
}

/// What the tools ask of the open document.
pub trait Picker {
    /// Take up a route here. `None` when it cannot start.
    fn route_start(&mut self, _raw: XY, at: XY, layer: &str) -> Option<Start> {
        Some(Start { at, layer: layer.into(), ..Start::default() })
    }
    fn route_lead(&mut self, _tools: &Tools, _raw: XY, from: XY, to: XY, straight_first: bool) -> Lead {
        let joined = self.connects(to);
        Lead { points: elbow45(from, to, straight_first), clear: true, joined, pushed: vec![] }
    }
    /// What tuning the track here comes to.
    fn tune_lead(&mut self, _tools: &Tools, _raw: XY) -> Option<Tuned> {
        None
    }
    /// Take up both halves of a pair here.
    fn pair_start(&mut self, _raw: XY, _layer: &str) -> Option<PairStart> {
        None
    }
    /// The way of the pair to `to`; with `vias`, ending on two of them.
    fn pair_lead(&mut self, _tools: &Tools, _nets: &Two<String>, _leg: &PairLeg, _raw: XY, _to: XY, _vias: Option<&Span>) -> PairLead {
        PairLead::default()
    }
    fn check_layer_change(&mut self, _tools: &Tools, next: &str, _toggle: bool, _span: Option<&Span>, _at: XY) -> Result<String, String> {
        Ok(next.into())
    }
    /// `span`: one that does not go all the way through.
    fn via_fits(&mut self, _tools: &Tools, _at: XY, _span: Option<&Span>) -> bool {
        true
    }
    /// What a microvia stack put down here starts on.
    fn stack_footing(&mut self, _stack: &Stack, _raw: XY, at: XY) -> Option<Footing> {
        Some(Footing { at, net: String::new(), steps: 1, micro: None })
    }
    /// Whether the first `steps` vias of a stack have room.
    fn stack_fits(&mut self, _net: &str, _stack: &Stack, _steps: usize) -> bool {
        true
    }
    /// The free end of `item` at `at`, or that close to `raw`, and what a click there begins.
    fn loose_end(&mut self, _item: u64, _raw: XY, _at: XY) -> Option<(XY, Starts)> {
        None
    }
    /// What an edit of whole items takes when these are chosen.
    fn workable(&mut self, ids: Vec<u64>) -> Vec<u64> {
        ids
    }
    /// What a command takes that changes nothing, for the net or the settings of these: a pad is itself.
    fn as_chosen(&mut self, ids: Vec<u64>) -> Vec<u64> {
        self.workable(ids)
    }
    /// These with what is only selected together with them.
    fn whole(&mut self, ids: Vec<u64>) -> Vec<u64> {
        ids
    }
    /// Tell the person why nothing happened.
    fn refuse(&mut self, _why: &str) {}
    /// How far from a point still counts as on it.
    fn reach(&self) -> f64 {
        0.
    }
    fn hit(&mut self, at: XY) -> Option<u64>;
    /// Items wholly inside `area`, or touching it when `touching`.
    fn within(&mut self, area: Rect, touching: bool) -> Vec<u64>;
    /// Whether a wire or track clicked here has reached something to connect to.
    fn connects(&mut self, at: XY) -> bool;
}

const PAIR_BLOCKED: &str = "The pair cannot get here within the rules";
const PADS_WIDENED: &str = "A pad goes only with its footprint, which is selected now. Delete once more to remove it";
const BLOCK_BLOCKED: &str = "There is no room for it there. Ctrl+click puts it down anyway";
const TRACKS_ALONG: &str = "What takes its tracks along cannot turn or flip on the way";
const NO_ROOM: &str = "There is no room for this stack here";
const BLOCKED: &str = "The track cannot get here within the rules";

#[derive(Clone, Debug, PartialEq)]
pub struct RouteRules {
    pub width: f64,
    pub via_size: f64,
    pub via_drill: f64,
    /// Micro vias have the size of the net's class, whatever is chosen for the others, as in KiCad.
    pub micro: (f64, f64),
    /// Each trace of a differential pair, and the space between them.
    pub pair_width: f64,
    pub pair_gap: f64,
    /// `V` switches between these two copper layers.
    pub pair: [String; 2],
}
impl Default for RouteRules {
    fn default() -> Self {
        Self { width: 0.2, via_size: 0.6, via_drill: 0.3, micro: (0.3, 0.1), pair_width: 0.2, pair_gap: 0.25, pair: ["F.Cu".into(), "B.Cu".into()] }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Phase {
    Idle,
    /// Button down, not yet moved past the drag threshold.
    /// `pulls`: what goes along when it is dragged from there.
    Pressed { at: XY, hit: Option<u64>, with: Vec<u64>, pulls: Vec<u64>, mods: Mods },
    /// Wires from several pins, one step of the grid long and on from there to the cursor.
    Lead { spots: Vec<PinSpot>, step: f64 },
    Marquee { from: XY, to: XY, mods: Mods },
    /// `picked`: started by the key, so a click drops it; otherwise a button release does.
    Carry { from: XY, to: XY, drag: bool, picked: bool, copy: bool },
    /// A corner or a side of the selected zone or drawing.
    Shape { grip: Grip, from: XY, to: Option<XY> },
    /// What is on the clipboard follows the cursor, held by `from`.
    Paste { text: std::sync::Arc<str>, shapes: std::sync::Arc<[Item]>, from: XY },
    /// Where wires come apart follows the cursor. `bends` are the corners made before it.
    /// `labels` are on them: which, on which wire, where.
    Part { ids: Vec<u64>, wires: Vec<[XY; 2]>, labels: Vec<(u64, usize, XY)>, at: XY, bends: Vec<XY>, slice: bool },
    /// The selection turns with the pointer, or to the angle that is typed.
    Turning(Box<Rotation>),
    /// Vertices fixed so far; the free end follows the cursor.
    Path { points: Vec<XY> },
    Routing { legs: Vec<Leg>, vias: Vec<XY>, spans: Vec<Option<Span>> },
    /// The vias of a staggered stack so far, of `steps`; the next one is towards the cursor. `routed`:
    /// it began at the end of a track, which goes on from its last via.
    Stepping { net: String, stack: Box<Stack>, steps: usize, next: XY, clear: bool, routed: bool },
    /// The last leg is being drawn; `drawn` has the traces of the ones before, `vias` what is between.
    Pairing { nets: Two<String>, legs: Vec<PairLeg>, drawn: Vec<Two<Vec<XY>>>, vias: Vec<Two>, spans: Vec<Option<Span>> },
}

/// What `R` and `F` find in the hand.
enum Hand<'a> {
    /// Nothing that is put down later, so they change the document.
    Empty,
    /// It cannot turn there.
    Stuck,
    Holds(&'a mut Twist),
}

pub struct Tools {
    mode: Mode,
    phase: Phase,
    /// The mouse drags with wires joined, as KiCad does on sheets, instead of moving.
    pub keeps_wires: bool,
    /// A click on a free end starts a wire there.
    pub self_starting: bool,
    /// The tool in hand came with such a click and goes once the wire is drawn.
    once: bool,
    /// The free end under the pointer.
    pub start: Option<(XY, Starts)>,
    /// How what is carried or pasted is held, once `R` or `F` changed that.
    twist: Option<Twist>,
    /// What is in the hand on a sheet as the engine draws it with this twist.
    pub laid: Option<(Twist, Vec<Item>)>,
    /// What a paste stands at, on a board.
    clip_angle: Option<f64>,
    /// By layer, the colour of the one on the other side.
    pub far: HashMap<i32, u32>,
    /// What comes along with the selection that is dragged.
    pulled: Option<Pulled>,
    /// The track or via that is dragged, once looked up, where it was taken hold of, and where it
    /// last had room.
    held: Option<Option<Held>>,
    grabbed: XY,
    /// The drag bends tracks at any angle.
    free: bool,
    dragged: Option<Dragged>,
    pub selection: BTreeSet<u64>,
    /// The points of the selected item, when it is one that has some.
    pub figure: Option<(u64, Drawn)>,
    /// The corner last taken hold of.
    grip: Option<Grip>,
    pub layer: String,
    pub graphic_width: f64,
    pub fill_polygon: bool,
    pub text_height: f64,
    /// The board's sizes for the layer that `graphic_width` and `text_height` were last set by.
    sized: Option<[f64; 4]>,
    pub grid: f64,
    /// What the next dimension starts with.
    pub dimensions: dimensions::Style,
    pub rules: RouteRules,
    /// The person chose the sizes, so a net class does not change them.
    pub own_sizes: bool,
    pub way: Way,
    /// A dragged track of a differential pair leaves the other half where it is.
    pub alone: bool,
    pub keep_loops: bool,
    /// The net being routed.
    pub net: String,
    lead: Option<Lead>,
    pair_lead: Option<PairLead>,
    tuned: Option<Tuned>,
    pub tune: TuneSpec,
    /// Settings for the next zone.
    pub zone: ZoneSpec,
    /// Angle for the next placed part.
    pub angle: f64,
    /// It is turned over before that, from left to right.
    over: bool,
    /// Unit and footprint for the next placed symbol.
    pub part: Part,
    /// Go on to the other units of a part once one is placed.
    pub all_units: bool,
    /// What a click would place, drawn about [0, 0].
    pub ghost: Vec<Item>,
    /// Straight run first, then the bend (`/` swaps).
    straight_first: bool,
    cursor: XY,
    /// A staggered stack goes on in any direction, not only in one of eight.
    pub any_way: bool,
    /// The mouse has been here, so `cursor` is real.
    seen: bool,
    /// What is still to be carried, one after another, and where each is now.
    each: Option<Each>,
    /// The selection in the order in which it was chosen, as of the last press.
    chosen_in: Vec<u64>,
}

/// Things that are carried one after another, each with its position and its name.
struct Each {
    items: Vec<(u64, XY, String)>,
    /// The one after the one that is carried now.
    next: usize,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            mode: Mode::Select,
            phase: Phase::Idle,
            keeps_wires: false,
            self_starting: false,
            once: false,
            start: None,
            pulled: None,
            held: None,
            free: false,
            grabbed: [0.; 2],
            dragged: None,
            selection: BTreeSet::new(),
            figure: None,
            grip: None,
            layer: "F.Cu".into(),
            graphic_width: 0.1,
            fill_polygon: false,
            text_height: 1.0,
            sized: None,
            grid: 0.,
            dimensions: Default::default(),
            rules: RouteRules::default(),
            own_sizes: false,
            way: Way::default(),
            alone: false,
            keep_loops: false,
            net: String::new(),
            lead: None,
            pair_lead: None,
            tuned: None,
            tune: TuneSpec::default(),
            zone: ZoneSpec::default(),
            angle: 0.,
            part: Part::default(),
            all_units: true,
            ghost: vec![],
            over: false,
            twist: None,
            laid: None,
            clip_angle: None,
            far: HashMap::new(),
            straight_first: true,
            cursor: [0.; 2],
            any_way: false,
            seen: false,
            each: None,
            chosen_in: vec![],
        }
    }
}

/// The colour of KiCad's anchors.
const TETHER: u32 = 0xff26e2ff;
fn sub(a: XY, b: XY) -> XY {
    [a[0] - b[0], a[1] - b[1]]
}
/// The points to take hold of: discs at the corners, smaller ones on the sides.
pub fn discs(grips: &[(Grip, XY)], picked: Option<Grip>, reach: f64) -> Vec<Item> {
    let disc = |at, r, color| Item { id: 0, layer: i32::MAX, color, shape: Shape::Circle(at, r, 0.) };
    let one = |&(grip, at): &(Grip, XY)| {
        let r = reach * if matches!(grip, Grip::Side(..)) { 0.6 } else { 0.9 };
        [disc(at, r, 0x10161eff), disc(at, r * 0.7, if picked == Some(grip) { 0xffe14dff } else { 0xffffffff })]
    };
    grips.iter().flat_map(one).collect()
}
fn dist(a: XY, b: XY) -> f64 {
    let [x, y] = sub(a, b);
    x.hypot(y)
}
fn same(a: XY, b: XY) -> bool {
    dist(a, b) < 1e-6
}
pub fn normal(a: XY, b: XY) -> Rect {
    [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
}

/// The vertices after `a` that reach `b` at right angles.
pub fn elbow90(a: XY, b: XY, horizontal_first: bool) -> Vec<XY> {
    let knee = if horizontal_first { [b[0], a[1]] } else { [a[0], b[1]] };
    let mut out = Vec::new();
    for p in [knee, b] {
        if !same(p, *out.last().unwrap_or(&a)) {
            out.push(p);
        }
    }
    out
}

/// For `Edit::BreakWires`: where each line comes apart, and its parts then, with corners at `to`.
pub fn parted(lines: &[[XY; 2]], at: XY, to: &[XY], slice: bool) -> Vec<(XY, Vec<[XY; 2]>)> {
    let place = |&[a, b]: &[XY; 2]| {
        let (v, w) = (sub(b, a), sub(at, a));
        let whole = v[0] * v[0] + v[1] * v[1];
        let t = if lines.len() > 1 || whole == 0. { 0.5 } else { ((v[0] * w[0] + v[1] * w[1]) / whole).clamp(0., 1.) };
        // To the nanometre, which is what a file holds.
        [0, 1].map(|i| ((a[i] + v[i] * t) * 1e6).round() / 1e6)
    };
    let first = lines.first().map_or([0.; 2], place);
    lines
        .iter()
        .map(|l| {
            let was = place(l);
            let corners = to.iter().map(|to| { let by = sub(*to, first); [was[0] + by[0], was[1] + by[1]] });
            let mut parts = vec![];
            let mut from = l[0];
            for corner in corners {
                parts.push([from, corner]);
                from = corner;
            }
            parts.push([if slice { was } else { from }, l[1]]);
            (was, parts)
        })
        .collect()
}

/// Where a label on a wire is when that comes apart at `place` and has corners at `to`: it stays while its part
/// of the wire goes through there, else it is at the closest point of it. At the ends of the whole it stays.
pub fn label_after(label: XY, [a, b]: [XY; 2], place: XY, to: &[XY]) -> XY {
    let far = |p: XY, q: XY| (p[0] - q[0]).hypot(p[1] - q[1]);
    let near = |p: XY, a: XY, b: XY| {
        let (v, w) = (sub(b, a), sub(p, a));
        let long = v[0] * v[0] + v[1] * v[1];
        let t = if long > 0. { ((v[0] * w[0] + v[1] * w[1]) / long).clamp(0., 1.) } else { 0. };
        // To what a sheet holds. Closer than that it is on the wire.
        let q = [0, 1].map(|i| ((a[i] + v[i] * t) * 1e4).round() / 1e4);
        if far(p, q) < 1.5e-4 { p } else { q }
    };
    let Some(first) = to.first().filter(|_| far(label, a) > 1e-4 && far(label, b) > 1e-4) else { return label };
    if far(label, a) <= far(place, a) + 1e-4 {
        return near(label, a, *first);
    }
    match to.get(1) {
        // A second corner is made in the piece it was on, which moved by as much as the first.
        Some(second) => near([0, 1].map(|i| label[i] + first[i] - place[i]), *first, *second),
        None => near(label, *first, b),
    }
}

/// `text` with its last number one higher, as many digits wide, as KiCad counts labels on.
pub fn counted_on(text: &str) -> String {
    let digits = |c: char| c.is_ascii_digit();
    let Some(end) = text.rfind(digits).map(|i| i + 1) else { return text.into() };
    let start = text[..end].rfind(|c| !digits(c)).map_or(0, |i| i + text[i..].chars().next().map_or(1, char::len_utf8));
    match text[start..end].parse::<u64>().ok().and_then(|n| n.checked_add(1)) {
        Some(n) => format!("{}{n:0width$}{}", &text[..start], &text[end..], width = end - start),
        None => text.into(),
    }
}

/// What Repeat Last Item does after this one on a sheet: the same 100 mil further down, with the
/// next number in a label.
pub fn repeated(edit: &Edit) -> Option<Edit> {
    let down = |p: &XY| [p[0], p[1] + 2.54];
    Some(match edit {
        Edit::Wire { points, bus } => Edit::Wire { points: points.iter().map(down).collect(), bus: *bus },
        Edit::Junction { at } => Edit::Junction { at: down(at) },
        Edit::NoConnect { at } => Edit::NoConnect { at: down(at) },
        Edit::Label { at, text, kind, turn, shape } => Edit::Label { at: down(at), text: counted_on(text), kind: *kind, turn: *turn, shape: shape.clone() },
        Edit::BusEntry { at, size } => Edit::BusEntry { at: down(at), size: *size },
        Edit::Unfold { at, size, net, label, turn, .. } => {
            // The wire follows by itself; the entry and its label are what one repeats.
            Edit::Unfold { at: down(at), size: *size, net: counted_on(net), label: down(label), turn: *turn, points: vec![] }
        }
        Edit::Text { layer, at, text, height, pen } => Edit::Text { layer: layer.clone(), at: down(at), text: text.clone(), height: *height, pen: *pen },
        Edit::Paste { text, from, to, .. } => Edit::Paste { text: crate::engine::counted_clip(text).ok()?, from: *from, to: down(to), numbers: None },
        // This one follows the cursor.
        Edit::PlaceSymbol { .. } => edit.clone(),
        _ => return None,
    })
}

/// The vertices after `a` that reach `b` with one straight and one 45-degree run.
pub fn elbow45(a: XY, b: XY, straight_first: bool) -> Vec<XY> {
    let [dx, dy] = sub(b, a);
    let diagonal = dx.abs().min(dy.abs());
    let step = [diagonal * dx.signum(), diagonal * dy.signum()];
    let knee = if straight_first { sub(b, step) } else { [a[0] + step[0], a[1] + step[1]] };
    let mut out = Vec::new();
    for p in [knee, b] {
        if !same(p, *out.last().unwrap_or(&a)) {
            out.push(p);
        }
    }
    out
}

fn angle_of(center: XY, p: XY) -> f64 {
    (p[1] - center[1]).atan2(p[0] - center[0])
}
/// How far `to` is from `from` turning one way, from 0 to a full turn.
fn turn(from: f64, to: f64, up: bool) -> f64 {
    (if up { to - from } else { from - to }).rem_euclid(std::f64::consts::TAU)
}
/// The arc about `center` from `start` towards `toward`: the short way round, or the long way.
pub fn arc_through(center: XY, start: XY, toward: XY, short: bool) -> Option<[XY; 3]> {
    let r = dist(center, start);
    let (from, to) = (angle_of(center, start), angle_of(center, toward));
    let ahead = turn(from, to, true);
    if r < 1e-6 || dist(center, toward) < 1e-6 || !(1e-6..std::f64::consts::TAU - 1e-6).contains(&ahead) {
        return None;
    }
    let sweep = if (ahead <= std::f64::consts::PI) == short { ahead } else { ahead - std::f64::consts::TAU };
    let on = |a: f64| [center[0] + r * a.cos(), center[1] + r * a.sin()];
    Some([start, on(from + sweep / 2.), on(to)])
}

/// Drop repeated points and the middle point of collinear runs that keep their direction.
pub fn simplify(points: &[XY]) -> Vec<XY> {
    let mut out: Vec<XY> = Vec::new();
    for &p in points {
        if out.last().is_some_and(|&q| same(p, q)) {
            continue;
        }
        if let [.., a, b] = out[..] {
            let (u, v) = (sub(b, a), sub(p, b));
            let cross = u[0] * v[1] - u[1] * v[0];
            if cross.abs() < 1e-9 && u[0] * v[0] + u[1] * v[1] > 0. {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

impl Mode {
    /// Parts from a library, which can be turned over before they are put down.
    fn puts_parts(&self) -> bool {
        matches!(self, Self::PlaceSymbol(_) | Self::PlaceUnit { .. } | Self::PlaceFootprint(_))
    }
}

impl Tools {
    pub fn mode(&self) -> &Mode {
        &self.mode
    }
    pub fn busy(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }
    /// Only choosing items: a press or a marquee, or two points being measured.
    pub fn selecting(&self) -> bool {
        self.mode == Mode::Measure || matches!(self.phase, Phase::Pressed { .. } | Phase::Marquee { .. })
    }
    /// New lines and texts get the sizes that the board has for their layer, until the person
    /// chooses others.
    pub fn follow_layer(&mut self) {
        // Lines on a sheet have no width of their own until they are given one.
        let kept = (self.layer == NOTES).then_some(self.graphic_width);
        let now = self.dimensions.sizes(&self.layer);
        if self.sized != Some(now) {
            self.sized = Some(now);
            (self.graphic_width, self.text_height) = (now[0], now[1]);
        }
        self.graphic_width = kept.unwrap_or(self.graphic_width);
    }
    /// How thick text is drawn: as the board says, and in proportion at another height.
    fn pen(&self) -> f64 {
        self.sized.filter(|s| s[1] > 0.).map_or(self.text_height * 0.15, |s| s[3] * self.text_height / s[1])
    }
    fn plate(&self, what: Plate, text: String, ends: [XY; 2]) -> Edit {
        let (ends, cells) = if what == Plate::Table { table_between(ends[0], ends[1], self.text_height, self.grid) } else { (ends, [1, 1]) };
        Edit::Plate { layer: self.layer.clone(), what, ends, text: if what == Plate::Table { String::new() } else { text }, height: self.text_height, pen: self.pen(), width: self.graphic_width, cells }
    }
    pub fn set_mode(&mut self, mode: Mode) {
        self.each = None;
        self.once = false;
        self.start = None;
        self.phase = Phase::Idle;
        self.lead = None;
        self.pair_lead = None;
        self.tuned = None;
        self.part = Part::default();
        // A label does not start out turned as the last part was.
        let sort = |m: &Mode| match m {
            Mode::Label { .. } | Mode::Inside { .. } | Mode::Unfold { .. } => 1,
            Mode::BusEntry => 2,
            _ => 0,
        };
        // The next unit lies as the one before; else a part that was turned over leaves nothing of it behind.
        let forget = self.over && !(self.mode.puts_parts() && mode.puts_parts());
        if forget || sort(&mode) != sort(&self.mode) {
            (self.over, self.angle) = (false, 0.);
        }
        self.mode = mode;
    }

    /// Escape: drop the operation, then the tool, then the selection, one per press.
    pub fn cancel(&mut self) {
        self.each = None;
        self.twist = None;
        (self.pulled, self.held, self.dragged) = (None, None, None);
        if self.busy() {
            self.leave_steps();
            self.phase = Phase::Idle;
            self.leave_once();
        } else if self.mode != Mode::Select {
            self.mode = Mode::Select;
        } else {
            self.selection.clear();
        }
    }

    /// A stack at the end of a track is given up: back to drawing tracks.
    fn leave_steps(&mut self) {
        if matches!(self.phase, Phase::Stepping { routed: true, .. }) {
            self.mode = Mode::Route;
        }
    }
    /// The wire that a click on a free end began is done, and its tool with it.
    fn leave_once(&mut self) {
        if std::mem::take(&mut self.once) {
            self.mode = Mode::Select;
        }
    }
    fn ids(&self) -> Vec<u64> {
        self.selection.iter().copied().collect()
    }
    fn select(&mut self, ids: impl IntoIterator<Item = u64>, mods: Mods) {
        if !mods.shift && !mods.ctrl {
            self.selection.clear();
        }
        for id in ids {
            if !(mods.ctrl && self.selection.remove(&id)) {
                self.selection.insert(id);
            }
        }
    }
    /// Take what is under the cursor when nothing is selected, as KiCad's hotkeys do.
    fn ensure_selection(&mut self, doc: &mut dyn Picker) -> bool {
        if !self.selection.is_empty() {
            self.selection = doc.workable(self.ids()).into_iter().collect();
        }
        if self.selection.is_empty() {
            let hit: Vec<u64> = doc.hit(self.cursor).into_iter().collect();
            let hit = doc.workable(hit);
            self.selection.extend(doc.whole(hit));
        }
        !self.selection.is_empty()
    }

    /// `G`: the nearest corner of a track, or a via, follows the cursor at any angle.
    pub fn pick_up_free(&mut self, doc: &mut dyn Picker) {
        self.pick_up(true, false, doc);
        self.free = true;
    }
    /// `M`, `D` or Ctrl+D: the selection follows the cursor until a click.
    pub fn pick_up(&mut self, drag: bool, copy: bool, doc: &mut dyn Picker) {
        self.free = false;
        self.grabbed = self.cursor;
        self.set_mode(Mode::Select);
        self.twist = None;
        (self.pulled, self.held, self.dragged) = (None, None, None);
        if self.ensure_selection(doc) {
            self.phase = Phase::Carry { from: self.cursor, to: self.cursor, drag, picked: true, copy };
        }
    }
    /// Ctrl+M: these follow the cursor one after another, each by its own position.
    pub fn carry_each(&mut self, items: Vec<(u64, XY, String)>) {
        self.set_mode(Mode::Select);
        self.each = Some(Each { items, next: 0 });
        self.carry_next();
    }
    fn carry_next(&mut self) {
        let Some(each) = &mut self.each else { return };
        let Some(&(id, from, _)) = each.items.get(each.next) else { return self.each = None };
        each.next += 1;
        {
            self.selection = [id].into_iter().collect();
            self.twist = None;
            // It comes to the cursor, wherever that is first seen.
            self.seen = true;
            self.phase = Phase::Carry { from, to: self.cursor, drag: false, picked: true, copy: false };
        }
    }
    /// Tab: this one stays where it was, and the next is carried. False when nothing waits in line.
    pub fn skip(&mut self) -> bool {
        let waits = self.each.is_some();
        if waits {
            self.phase = Phase::Idle;
            self.carry_next();
        }
        waits
    }
    /// What is carried now when things are carried one after another: its name, which it is, of how many.
    pub fn in_line(&self) -> Option<(&str, usize, usize)> {
        self.each.as_ref().and_then(|e| Some((e.items.get(e.next.checked_sub(1)?)?.2.as_str(), e.next, e.items.len())))
    }
    /// The selection, first chosen first. What one marquee took in is in no special order.
    pub fn in_order(&mut self) -> Vec<u64> {
        self.chosen_in = self.ordered();
        self.chosen_in.clone()
    }
    /// The same, without remembering what is new in it.
    pub fn ordered(&self) -> Vec<u64> {
        let Self { chosen_in, selection, .. } = self;
        let was: std::collections::HashSet<u64> = chosen_in.iter().copied().collect();
        chosen_in.iter().filter(|id| selection.contains(id)).chain(selection.iter().filter(|id| !was.contains(id))).copied().collect()
    }
    /// Ctrl+V: `shapes`, drawn from `text`, follow the cursor until a click.
    pub fn hold(&mut self, text: String, shapes: Vec<Item>, from: XY) {
        self.set_mode(Mode::Select);
        self.twist = None;
        self.clip_angle = if self.keeps_wires { None } else { crate::engine::clip_angle(&text) };
        self.phase = Phase::Paste { text: text.into(), shapes: shapes.into(), from };
    }
    /// A wire is being broken and has corners already: these stay when the rest is given up.
    pub fn bending(&self) -> bool {
        matches!(&self.phase, Phase::Part { bends, .. } if !bends.is_empty())
    }
    /// These wires come apart; the place follows the cursor until a click.
    pub fn part(&mut self, ids: Vec<u64>, wires: Vec<[XY; 2]>, labels: Vec<(u64, usize, XY)>, at: XY, slice: bool) {
        self.set_mode(Mode::Select);
        self.selection = ids.iter().copied().collect();
        self.phase = Phase::Part { ids, wires, labels, at, bends: vec![], slice };
    }
    /// Selected in this order.
    pub fn choose(&mut self, ids: &[u64]) {
        self.selection = ids.iter().copied().collect();
        self.chosen_in.clear();
        for id in ids {
            if !self.chosen_in.contains(id) {
                self.chosen_in.push(*id);
            }
        }
    }
    /// Wires from these ends, whose other ends follow the cursor until a click.
    pub fn lead(&mut self, spots: Vec<PinSpot>, step: f64) {
        self.set_mode(Mode::Select);
        self.phase = Phase::Lead { spots, step };
    }
    /// How far the other ends of those wires are moved: the first of them is at the cursor.
    fn led_by(&self, spots: &[PinSpot], step: f64) -> XY {
        spots.first().map_or([0.; 2], |s| [0, 1].map(|i| self.cursor[i] - s.at[i] - s.away[i] * step))
    }
    pub fn holding(&self) -> bool {
        matches!(self.phase, Phase::Paste { .. })
    }
    /// The selection, or what is under the cursor.
    pub fn chosen(&mut self, doc: &mut dyn Picker) -> Vec<u64> {
        self.ensure_selection(doc);
        self.ids()
    }
    /// The same for a command that only asks about them.
    pub fn asked(&mut self, doc: &mut dyn Picker) -> Vec<u64> {
        let ids = if self.selection.is_empty() { doc.hit(self.cursor).into_iter().collect() } else { self.ids() };
        let ids = doc.as_chosen(ids);
        self.selection = if self.selection.is_empty() { doc.whole(ids) } else { ids }.into_iter().collect();
        self.ids()
    }
    /// `R`: turn the part being placed, otherwise the selection about `center` (or the cursor). What stands
    /// at the angle `from` goes to the next multiple of `degrees`, as in KiCad.
    pub fn rotate(&mut self, degrees: f64, center: Option<XY>, from: Option<f64>, doc: &mut dyn Picker) -> Vec<Edit> {
        if let Phase::Turning(turn) = &mut self.phase {
            turn.step(degrees);
            return vec![];
        }
        if matches!(self.mode, Mode::PlaceSymbol(_) | Mode::PlaceUnit { .. } | Mode::PlaceFootprint(_) | Mode::Label { .. } | Mode::Inside { .. } | Mode::BusEntry | Mode::Unfold { .. }) {
            self.angle = (self.angle + degrees).rem_euclid(360.);
            return vec![];
        }
        let from = if self.holding() { self.clip_angle } else { from };
        match self.twisted(center, doc) {
            Hand::Empty => {}
            Hand::Stuck => return vec![],
            Hand::Holds(twist) => {
                twist.turn(from.map_or(degrees, |at| rotation::to_next(twist.stands(at), degrees)));
                return vec![];
            }
        }
        if self.holding() || !self.ensure_selection(doc) {
            return vec![];
        }
        let degrees = from.map_or(degrees, |at| rotation::to_next(at, degrees));
        vec![Edit::Rotate { ids: self.ids(), center: center.unwrap_or(self.cursor), degrees }]
    }
    /// Turn the selection with the pointer. `at` is what it stands at, `pointer` where that is unless it is
    /// at the pivot.
    pub fn turn_freely(&mut self, pivot: XY, at: f64, pointer: Option<XY>) {
        if self.mode == Mode::Select && !self.busy() && !self.selection.is_empty() {
            self.phase = Phase::Turning(Box::new(Rotation::new(self.ids(), pivot, at, pointer)));
        }
    }
    pub fn turning(&self) -> Option<&Rotation> {
        if let Phase::Turning(turn) = &self.phase { Some(turn) } else { None }
    }
    pub fn turning_mut(&mut self) -> Option<&mut Rotation> {
        if let Phase::Turning(turn) = &mut self.phase { Some(turn) } else { None }
    }
    /// It stays where it was turned to. Goes on when what is typed is no angle.
    pub fn end_turn(&mut self) -> Vec<Edit> {
        let Some(turn) = self.turning().filter(|t| t.valid()) else { return vec![] };
        let edit = turn.turn().map(|degrees| Edit::Rotate { ids: turn.ids.clone(), center: turn.pivot, degrees });
        self.phase = Phase::Idle;
        edit.into_iter().collect()
    }
    /// What `R` and `F` do to what is in the hand becomes part of putting it down, as in KiCad. One item is
    /// held by its own place, several by the cursor.
    fn twisted(&mut self, center: Option<XY>, doc: &mut dyn Picker) -> Hand<'_> {
        let about = match &self.phase {
            Phase::Paste { from, .. } => *from,
            Phase::Carry { copy: false, .. } if self.has_hold().is_some() => {
                doc.refuse(TRACKS_ALONG);
                return Hand::Stuck;
            }
            // Pins of a sheet turn within it, wherever they are held.
            Phase::Carry { copy: false, .. } if self.holds_pins() => return Hand::Empty,
            Phase::Carry { from, .. } => center.filter(|_| self.selection.len() == 1).unwrap_or(*from),
            _ => return Hand::Empty,
        };
        Hand::Holds(self.twist.get_or_insert(Twist::new(about)))
    }
    /// Whether what is selected are pins of sheets, which go along the edges.
    fn holds_pins(&self) -> bool {
        self.keeps_wires && !self.selection.is_empty() && self.selection.iter().all(|id| crate::engine::is_piece(*id) && !crate::engine::is_sheet_field(*id))
    }
    /// How the next part lies at `at`.
    fn lies(&self, at: XY) -> Twist {
        Twist { over: self.over, turn: super::rotation::half(self.angle), ..Twist::new(at) }
    }
    /// Where a point of what is carried would be put down.
    pub fn lands(&self, p: XY) -> XY {
        let p = self.twist.map_or(p, |t| t.point(p));
        self.carried().map_or(p, |d| [p[0] + d[0], p[1] + d[1]])
    }
    /// Shapes in the hand, `d` from where they were.
    fn held_shapes<'a>(&'a self, items: impl Iterator<Item = &'a Item> + 'a, d: XY) -> impl Iterator<Item = Item> + 'a {
        let laid = self.laid.as_ref().filter(|l| Some(l.0) == self.twist);
        let drawn = laid.into_iter().flat_map(|l| &l.1).map(move |i| Item { id: 0, shape: shifted(&i.shape, d), color: (i.color & !0xff) | 0xb0, ..*i });
        drawn.chain(items.filter(move |_| laid.is_none()).map(move |i| {
            let color = if self.twist.is_some_and(|t| t.over) { *self.far.get(&i.layer).unwrap_or(&i.color) } else { i.color };
            Item { id: 0, shape: self.twisted_shape(&i.shape, d), color: (color & !0xff) | 0xb0, ..*i }
        }))
    }
    /// A shape as it is held, `d` from where it was.
    fn twisted_shape(&self, shape: &Shape, d: XY) -> Shape {
        match (&self.twist, shape) {
            (None, shape) => shifted(shape, d),
            // On a sheet text is never upside down.
            (Some(t), Shape::Text(p, s, h, a)) if self.keeps_wires => {
                let turn = if t.turn.rem_euclid(180.) == 90. { 90. - a.rem_euclid(180.) } else { *a };
                shifted(&Shape::Text(t.point(*p), s.clone(), *h, turn), d)
            }
            (Some(t), shape) => shifted(&t.shape(shape), d),
        }
    }
    /// How it is held, when that is on a sheet.
    pub fn on_sheet_twist(&self) -> Option<Twist> {
        self.twist.filter(|_| self.keeps_wires && matches!(self.phase, Phase::Paste { .. } | Phase::Carry { .. }))
    }
    /// What `R`, `X` and `Y` came to so far, where it was picked up.
    pub fn turns_in_hand(&self) -> Vec<Edit> {
        Self::untwist(self.twist, &[], &[], [0.; 2]).collect()
    }
    /// The same for the document, once it is `d` away. `all` with what came along, which only `ids` change places in.
    fn untwist(twist: Option<Twist>, ids: &[u64], all: &[u64], d: XY) -> impl Iterator<Item = Edit> + use<> {
        let (own, ids) = (ids.to_vec(), all.to_vec());
        twist.into_iter().flat_map(move |t| {
            let center = [t.about[0] + d[0], t.about[1] + d[1]];
            let down = t.over && t.turn.abs() == 180.;
            let mirror = if down { Mirror::Vertical } else { Mirror::Horizontal };
            let flip = t.over.then(|| Edit::Flip { ids: ids.clone(), center, mirror });
            let turn = (!down && t.turn.abs() > 5e-7).then(|| Edit::Rotate { ids: ids.clone(), center, degrees: t.turn });
            let swaps = (0..t.swaps).map({
                let own = own.clone();
                move |_| Edit::SwapPlaces { ids: own.clone() }
            });
            swaps.chain(flip).chain(turn)
        })
    }
    /// What is in the hand changes places there, as in KiCad. False when it is not held so.
    pub fn swap_in_hand(&mut self, doc: &mut dyn Picker) -> bool {
        // Wires that are dragged along go to the places, whatever takes them.
        if let Phase::Carry { from, drag: true, copy: false, .. } = self.phase && self.keeps_wires {
            self.twist.get_or_insert(Twist::new(from)).swaps += 1;
            return true;
        }
        let Hand::Holds(twist) = self.twisted(None, doc) else { return false };
        twist.swaps += 1;
        true
    }
    pub fn swap_back(&mut self) {
        if let Some(t) = &mut self.twist {
            t.swaps = t.swaps.saturating_sub(1);
        }
    }
    pub fn flip(&mut self, center: Option<XY>, mirror: Mirror, doc: &mut dyn Picker) -> Vec<Edit> {
        match self.twisted(center, doc) {
            Hand::Empty => {}
            Hand::Stuck => return vec![],
            Hand::Holds(twist) => {
                twist.flip(mirror);
                return vec![];
            }
        }
        if self.mode.puts_parts() {
            let mut lies = self.lies([0.; 2]);
            lies.flip(mirror);
            (self.over, self.angle) = (lies.over, lies.turn.rem_euclid(360.));
            return vec![];
        }
        if self.holding() || !self.ensure_selection(doc) {
            return vec![];
        }
        vec![Edit::Flip { ids: self.ids(), center: center.unwrap_or(self.cursor), mirror }]
    }
    pub fn delete(&mut self, doc: &mut dyn Picker) -> Vec<Edit> {
        if self.busy() {
            self.step_back();
            return vec![];
        }
        if self.widen_pads(doc) || !self.ensure_selection(doc) {
            return vec![];
        }
        let ids = self.ids();
        self.selection.clear();
        vec![Edit::Delete { ids }]
    }
    /// As in KiCad chosen pads are not deleted at once with all of their footprints: these are selected, to be seen
    /// and deleted by the next press. Whether that was so.
    pub fn widen_pads(&mut self, doc: &mut dyn Picker) -> bool {
        if !self.selection.iter().any(|id| crate::engine::is_pad(*id)) {
            return false;
        }
        let whole = doc.workable(self.ordered());
        let more = whole.iter().any(|id| !self.selection.contains(id));
        self.choose(&whole);
        if more {
            doc.refuse(PADS_WIDENED);
        }
        more
    }
    /// Backspace while drawing: undo the last vertex.
    pub fn step_back(&mut self) {
        match &mut self.phase {
            Phase::Path { points } => {
                points.pop();
                // The label stays on the wire, and comes loose with its last vertex.
                if let Mode::Unfold { label, .. } = &mut self.mode {
                    *label = label.filter(|l| points[1.min(points.len())..].contains(l)).or(points.last().copied()).filter(|_| points.len() > 1);
                    if label.is_none() {
                        points.clear();
                    }
                }
                if points.is_empty() {
                    self.phase = Phase::Idle;
                }
            }
            Phase::Pairing { legs, drawn, vias, spans, .. } => {
                self.pair_lead = None;
                let leg = legs.last_mut().expect("a pair has a leg");
                match leg.clicks.pop() {
                    Some(before) => leg.corners = before,
                    None if leg.alone.is_some() => {
                        let alone = leg.alone.take().expect("just looked");
                        leg.from = [alone[0][0], alone[1][0]];
                    }
                    None => {
                        legs.pop();
                        drawn.pop();
                        vias.pop();
                        spans.pop();
                    }
                }
                match legs.last() {
                    Some(leg) => self.layer = leg.layer.clone(),
                    None => self.phase = Phase::Idle,
                }
            }
            Phase::Stepping { stack, .. } => {
                stack.hops.pop();
                if stack.hops.is_empty() {
                    self.leave_steps();
                    self.phase = Phase::Idle;
                }
            }
            Phase::Routing { legs, vias, spans } => {
                let leg = legs.last_mut().expect("a route has a leg");
                leg.points.pop();
                if leg.points.is_empty() {
                    legs.pop();
                    vias.pop();
                    spans.pop();
                }
                match legs.last() {
                    Some(leg) => self.layer = leg.layer.clone(),
                    None => self.phase = Phase::Idle,
                }
            }
            _ => {}
        }
    }
    /// Straight first, then the bend.
    pub fn straight(&self) -> bool {
        self.straight_first
    }
    /// How far whole items are being carried away from their connections.
    pub fn carried(&self) -> Option<XY> {
        match self.phase {
            Phase::Carry { from, to, drag: false, copy: false, .. } => Some(sub(to, from)),
            _ => None,
        }
    }
    /// What is dragged on a sheet, until it is known what comes along.
    pub fn dragged(&self) -> Option<Vec<u64>> {
        let on = self.keeps_wires && self.pulled.is_none() && matches!(self.phase, Phase::Carry { drag, copy: false, .. } if drag || self.holds_pins());
        on.then(|| self.ids())
    }
    /// What the mouse or a key drags on a board and where, until it is looked up; and whether at any angle.
    pub fn to_hold(&self) -> Option<(Vec<u64>, XY, bool)> {
        let Phase::Carry { from, drag, picked, copy: false, .. } = self.phase else { return None };
        let on = self.held.is_none() && self.each.is_none() && (drag || !picked) && !self.selection.is_empty();
        on.then(|| (self.ids(), if picked { from } else { self.grabbed }, self.free))
    }
    /// Whether it is dragged with what is joined to it, not only moved.
    pub fn drags(&self) -> bool {
        matches!(self.phase, Phase::Carry { drag: true, .. })
    }
    /// What was picked up stays where it is.
    pub fn let_go(&mut self) {
        (self.pulled, self.held, self.dragged) = (None, None, None);
        self.twist = None;
        self.phase = Phase::Idle;
    }
    pub fn at(&self) -> XY {
        self.cursor
    }
    pub fn take_hold(&mut self, held: Option<Held>) {
        self.held = Some(held);
    }
    pub fn has_hold(&self) -> Option<&Held> {
        self.held.as_ref().filter(|_| matches!(self.phase, Phase::Carry { .. }))?.as_ref()
    }
    /// Where there is no room it stays as it last was.
    pub fn led(&mut self, lead: Dragged) {
        // A block is shown where it would lie all the same.
        if lead.clear || self.has_hold().is_some_and(|h| h.block().is_some()) {
            self.dragged = Some(lead);
        }
    }
    pub fn pull(&mut self, pulled: Pulled) {
        self.pulled = Some(pulled);
    }
    /// The nets being drawn.
    pub fn drawing(&self) -> Vec<&str> {
        match &self.phase {
            Phase::Routing { .. } => vec![&self.net],
            Phase::Pairing { nets, .. } => nets.iter().map(String::as_str).collect(),
            Phase::Stepping { net, .. } if !net.is_empty() => vec![net],
            _ => vec![],
        }
    }
    /// While a track is drawn: its net, where it began and where it now ends.
    pub fn heading(&self) -> Option<(&str, XY, XY)> {
        let Phase::Routing { legs, .. } = &self.phase else { return None };
        let head = self.route_tail(legs).last().or(legs.last()?.points.last()).copied()?;
        Some((&self.net, *legs.first()?.points.first()?, head))
    }
    pub fn swap_posture(&mut self) {
        self.straight_first = !self.straight_first;
    }

    pub fn pair_sizes(&self) -> PairSizes {
        let r = &self.rules;
        PairSizes { width: r.pair_width, gap: r.pair_gap, via: r.via_size, drill: r.via_drill }
    }
    /// Drawing tracks, so what is under the cursor matters at every move.
    pub fn routing(&self) -> bool {
        matches!(self.phase, Phase::Routing { .. } | Phase::Pairing { .. })
    }
    /// The tool looks at what is under the cursor at every move.
    pub fn guided(&self) -> bool {
        self.routing() || self.mode == Mode::Tune || matches!(self.phase, Phase::Stepping { .. })
    }
    pub fn tuned(&self) -> Option<&Tuned> {
        self.tuned.as_ref().filter(|_| self.mode == Mode::Tune)
    }
    /// The pair's nets and the length of each half so far.
    pub fn paired(&self) -> Option<(&Two<String>, Two<f64>)> {
        let Phase::Pairing { nets, drawn, .. } = &self.phase else { return None };
        let last = self.pair_lead.as_ref().map(|l| &l.traces);
        if drawn.is_empty() && last.is_none_or(|t| t[0].is_empty()) {
            return None;
        }
        Some((nets, [0, 1].map(|i| drawn.iter().chain(last).map(|t| pair::span(&t[i])).fold(0., |a, b| a + b))))
    }
    fn guide_pair(&mut self, raw: XY, vias: Option<&Span>, doc: &mut dyn Picker) {
        let ask = match &self.phase {
            Phase::Pairing { nets, legs, .. } => legs.last().map(|l| (nets.clone(), l.clone())),
            _ => None,
        };
        self.pair_lead = ask.map(|(nets, leg)| doc.pair_lead(self, &nets, &leg, raw, self.cursor, vias));
    }
    fn pair_down(&mut self, raw: XY, doc: &mut dyn Picker) -> Vec<Edit> {
        if !matches!(self.phase, Phase::Pairing { .. }) {
            let Some(start) = doc.pair_start(raw, &self.layer) else { return vec![] };
            if !self.own_sizes {
                let r = &mut self.rules;
                r.pair_width = start.width.unwrap_or(r.pair_width);
                r.pair_gap = start.gap.unwrap_or(r.pair_gap);
                r.via_size = start.via_size.unwrap_or(r.via_size);
                r.via_drill = start.via_drill.unwrap_or(r.via_drill);
            }
            self.rules.micro = start.micro.unwrap_or(self.rules.micro);
            self.layer = start.layer.clone();
            let leg = PairLeg::new(start.layer, start.at);
            self.phase = Phase::Pairing { nets: start.nets, legs: vec![leg], drawn: vec![], vias: vec![], spans: vec![] };
            self.guide_pair(raw, None, doc);
            return vec![];
        }
        self.guide_pair(raw, None, doc);
        let lead = self.pair_lead.take().unwrap_or_default();
        if lead.traces[0].is_empty() || !lead.clear {
            doc.refuse(PAIR_BLOCKED);
            self.pair_lead = Some(lead);
            return vec![];
        }
        if lead.end.is_some() {
            if let Phase::Pairing { drawn, .. } = &mut self.phase {
                drawn.push(lead.traces);
            }
            return self.finish();
        }
        if let Phase::Pairing { legs, .. } = &mut self.phase {
            let leg = legs.last_mut().expect("a pair has a leg");
            if let Some(at) = lead.gathered {
                (leg.from, leg.alone) = (at, Some(lead.traces));
                self.guide_pair(raw, None, doc);
                return vec![];
            }
            leg.clicks.push(std::mem::replace(&mut leg.corners, lead.corners));
        }
        self.guide_pair(raw, None, doc);
        vec![]
    }
    /// Both halves of a pair down to `next` through a via each.
    fn pair_to(&mut self, next: String, span: Option<Span>, toggle: bool, raw: XY, doc: &mut dyn Picker) {
        let whole = Span { ends: ["F.Cu", "B.Cu"].map(String::from), micro: false, size: self.rules.via_size, drill: self.rules.via_drill, stack: None };
        self.guide_pair(raw, Some(span.as_ref().unwrap_or(&whole)), doc);
        let lead = self.pair_lead.take().unwrap_or_default();
        let (Some(at), true) = (lead.end, lead.clear) else {
            doc.refuse("Two vias do not fit here");
            return self.guide_pair(raw, None, doc);
        };
        for centre in at {
            if let Err(reason) = doc.check_layer_change(self, &next, toggle, span.as_ref(), centre) {
                doc.refuse(&reason);
                return self.guide_pair(raw, None, doc);
            }
        }
        if let Phase::Pairing { legs, drawn, vias, spans, .. } = &mut self.phase {
            let last = legs.last().expect("a pair has a leg");
            let mut before = last.before.clone();
            before.traces.push((last.layer.clone(), lead.traces.clone()));
            before.vias.push((at, span.clone().unwrap_or(whole)));
            legs.push(PairLeg { before, ..PairLeg::new(next.clone(), at) });
            drawn.push(lead.traces);
            vias.push(at);
            spans.push(span);
        }
        self.layer = next;
        self.guide_pair(raw, None, doc);
    }

    fn route_tail(&self, legs: &[Leg]) -> Vec<XY> {
        if let Some(lead) = &self.lead {
            return lead.points.clone();
        }
        let from = *legs.last().and_then(|l| l.points.last()).expect("a route has a start");
        elbow45(from, self.cursor, self.straight_first)
    }

    /// Work out the way from the last corner to the cursor. `raw` is the pointer off the grid.
    pub fn guide(&mut self, raw: XY, doc: &mut dyn Picker) {
        if self.mode == Mode::Tune {
            self.tuned = doc.tune_lead(self, raw);
            return;
        }
        if matches!(self.phase, Phase::Pairing { .. }) {
            return self.guide_pair(raw, None, doc);
        }
        if let Phase::Stepping { net, stack, next, clear, .. } = &mut self.phase {
            *next = stack.onward(raw, self.any_way);
            let mut then = stack.clone();
            then.hops.push(*next);
            *clear = doc.stack_fits(net, &then, then.hops.len());
            return;
        }
        let from = match &self.phase {
            Phase::Routing { legs, .. } => legs.last().and_then(|l| l.points.last()).copied(),
            _ => None,
        };
        self.lead = from.map(|from| doc.route_lead(self, raw, from, self.cursor, self.straight_first));
    }
    /// The layer the next leg runs on.
    pub fn leg_layer(&self) -> &str {
        match &self.phase {
            Phase::Routing { legs, .. } => legs.last().map_or(&self.layer, |l| &l.layer),
            Phase::Pairing { legs, .. } => legs.last().map_or(&self.layer, |l| &l.layer),
            _ => &self.layer,
        }
    }
    /// The net and the length so far, while routing.
    pub fn routed(&self) -> Option<(&str, f64)> {
        let Phase::Routing { legs, .. } = &self.phase else { return None };
        let run = |p: &[XY]| p.windows(2).map(|w| dist(w[0], w[1])).sum::<f64>();
        let mut tail = vec![*legs.last()?.points.last()?];
        tail.extend(self.route_tail(legs));
        Some((&self.net, legs.iter().map(|l| run(&l.points)).sum::<f64>() + run(&tail)))
    }

    /// `V`: while routing, a via at the cursor and on to the other layer of the pair.
    pub fn via(&mut self, raw: XY, doc: &mut dyn Picker) {
        let other = usize::from(self.leg_layer() == self.rules.pair[0]);
        self.change_layer(self.rules.pair[other].clone(), None, true, raw, doc);
        if !self.busy() {
            self.set_mode(Mode::Via);
        }
    }
    /// Carry on on another layer: through a via while routing.
    pub fn go_to(&mut self, next: String, raw: XY, doc: &mut dyn Picker) {
        self.go_through(next, None, raw, doc);
    }
    /// The same through a via that only spans some layers.
    pub fn go_through(&mut self, next: String, span: Option<Span>, raw: XY, doc: &mut dyn Picker) {
        self.change_layer(next, span, false, raw, doc);
    }
    fn change_layer(&mut self, next: String, span: Option<Span>, toggle: bool, raw: XY, doc: &mut dyn Picker) {
        if matches!(self.phase, Phase::Pairing { .. }) && self.leg_layer() != next {
            return self.pair_to(next, span, toggle, raw, doc);
        }
        if !matches!(self.phase, Phase::Routing { .. }) {
            // The via tool keeps the layer in hand.
            return;
        }
        if self.leg_layer() == next {
            return;
        }
        self.guide(raw, doc);
        let lead = self.lead.take().unwrap_or_default();
        let Phase::Routing { legs, .. } = &self.phase else { return };
        let at = lead.points.last().or_else(|| legs.last()?.points.last()).copied().unwrap_or(self.cursor);
        if self.way != Way::Free && !lead.clear {
            return doc.refuse("The track cannot get here");
        }
        let next = match doc.check_layer_change(self, &next, toggle, span.as_ref(), at) {
            Ok(layer) => layer,
            Err(reason) => {
                self.lead = Some(lead);
                return doc.refuse(&reason);
            }
        };
        if self.way != Way::Free && !doc.via_fits(self, at, span.as_ref()) {
            return doc.refuse("A via does not fit here");
        }
        if let Phase::Routing { legs, vias, spans } = &mut self.phase {
            legs.last_mut().expect("a route has a leg").points.extend(lead.points);
            legs.push(Leg { layer: next.clone(), points: vec![at] });
            vias.push(at);
            spans.push(span);
        }
        self.layer = next;
        self.guide(raw, doc);
    }
    /// `Ctrl+Shift+V`: this stack at the end of the track being drawn, which goes on at its other end.
    pub fn stack_through(&mut self, stack: Stack, raw: XY, doc: &mut dyn Picker) -> Vec<Edit> {
        let now = self.leg_layer().to_owned();
        if !matches!(self.phase, Phase::Routing { .. }) {
            doc.refuse("Draw a single track first. The stack comes at its end");
            return vec![];
        }
        let stack = if stack.ends[1] == now { stack.turned() } else { stack };
        if stack.ends[0] != now {
            doc.refuse(&format!("The track is on {now}. This stack joins {} and {}", stack.ends[0], stack.ends[1]));
            return vec![];
        }
        let stack = self.sized(stack, Some(self.rules.micro));
        if let Err(why) = stack.check() {
            doc.refuse(&why);
            return vec![];
        }
        if !stack.staggered {
            // The size that the class gives, for the drawing and the room it needs.
            let mut span = stack.span();
            if stack.by_class {
                (span.size, span.drill) = self.rules.micro;
            }
            self.change_layer(stack.ends[1].clone(), Some(span), false, raw, doc);
            return vec![];
        }
        self.guide(raw, doc);
        let lead = self.lead.take().unwrap_or_default();
        if !lead.clear {
            doc.refuse("The track cannot get here");
            return vec![];
        }
        let Phase::Routing { legs, .. } = &self.phase else { return vec![] };
        let at = lead.points.last().or_else(|| legs.last()?.points.last()).copied().unwrap_or(self.cursor);
        let stack = Stack { hops: vec![at], ..stack };
        let Some(footing) = doc.stack_footing(&stack, at, at) else { return vec![] };
        if !doc.stack_fits(&self.net, &stack, 1) {
            doc.refuse(NO_ROOM);
            self.lead = Some(lead);
            return vec![];
        }
        if let Phase::Routing { legs, .. } = &mut self.phase {
            legs.last_mut().expect("a route has a leg").points.extend(lead.points);
        }
        let net = self.net.clone();
        let made = self.finish();
        self.mode = Mode::Stack(Box::new(Stack { hops: vec![], ..stack.clone() }));
        self.phase = Phase::Stepping { net, next: stack.onward(raw, false), stack: Box::new(stack), steps: footing.steps, clear: true, routed: true };
        self.guide(raw, doc);
        made
    }
    fn sized(&self, stack: Stack, micro: Option<(f64, f64)>) -> Stack {
        let (size, drill) = match micro {
            Some(class) if stack.by_class => class,
            _ => (self.rules.via_size, self.rules.via_drill),
        };
        stack.sized(size, drill)
    }
    fn stack_down(&mut self, stack: Stack, raw: XY, at: XY, mods: Mods, doc: &mut dyn Picker) -> Vec<Edit> {
        if let Phase::Stepping { net, stack, steps, routed, .. } = &mut self.phase {
            stack.hops.push(stack.onward(raw, mods.ctrl));
            if !doc.stack_fits(net, stack, stack.hops.len()) {
                stack.hops.pop();
                doc.refuse(NO_ROOM);
                return vec![];
            }
            if stack.hops.len() < *steps {
                self.guide(raw, doc);
                return vec![];
            }
            let (net, stack, routed) = (std::mem::take(net), (**stack).clone(), *routed);
            self.phase = Phase::Idle;
            if routed {
                // The track goes on from the last via.
                self.mode = Mode::Route;
                self.layer = stack.ends[1].clone();
                let leg = Leg { layer: self.layer.clone(), points: stack.hops.last().copied().into_iter().collect() };
                self.net = net.clone();
                self.phase = Phase::Routing { legs: vec![leg], vias: vec![], spans: vec![] };
            }
            return vec![Edit::Stack { stack, net, was: None, ids: vec![] }];
        }
        let Some(footing) = doc.stack_footing(&stack, raw, at) else { return vec![] };
        let stack = Stack { hops: vec![footing.at], ..self.sized(stack, footing.micro) };
        if let Err(why) = stack.check() {
            doc.refuse(&why);
            return vec![];
        }
        if !doc.stack_fits(&footing.net, &stack, if stack.staggered { 1 } else { footing.steps }) {
            doc.refuse(NO_ROOM);
            return vec![];
        }
        if !stack.staggered || footing.steps == 1 {
            return vec![Edit::Stack { stack, net: footing.net, was: None, ids: vec![] }];
        }
        self.phase = Phase::Stepping { net: footing.net, next: footing.at, stack: Box::new(stack), steps: footing.steps, clear: true, routed: false };
        self.guide(raw, doc);
        vec![]
    }
    /// How many vias of a staggered stack are down, and of how many.
    pub fn stepping(&self) -> Option<(usize, usize)> {
        let Phase::Stepping { stack, steps, .. } = &self.phase else { return None };
        Some((stack.hops.len(), *steps))
    }
    /// Where the cursor is on the grid.
    pub fn spot(&self) -> XY {
        self.cursor
    }

    pub fn point(&mut self, at: XY) {
        self.cursor = at;
        if !std::mem::replace(&mut self.seen, true) {
            // Picked up by key before the mouse came: carried from where it first appears.
            if let Phase::Carry { from, to, .. } = &mut self.phase {
                (*from, *to) = (at, at);
            }
        }
    }
    pub fn moved(&mut self, at: XY, threshold: f64) {
        self.moved_to(at, at, threshold);
    }
    /// `raw` is the mouse itself, `at` where the grid puts it. As in KiCad a selection box goes by the mouse.
    pub fn moved_to(&mut self, raw: XY, at: XY, threshold: f64) {
        self.point(at);
        let grabbed = self.grabbed;
        match &mut self.phase {
            Phase::Pressed { at: from, with, pulls, mods, .. } if dist(*from, at) > threshold || pulls.is_empty() && dist(grabbed, raw) > threshold => {
                let (from, with, pulls, mods) = (*from, std::mem::take(with), std::mem::take(pulls), *mods);
                (self.pulled, self.held, self.dragged) = (None, None, None);
                self.twist = None;
                self.free = false;
                self.phase = match pulls.first() {
                    Some(id) => {
                        if !self.selection.contains(id) || self.selection.iter().any(|id| crate::engine::is_pad(*id)) {
                            // A pin is pulled with its symbol, and a pad with its footprint.
                            self.select(if with.contains(id) { with } else { pulls }, mods);
                            self.selection.retain(|id| !crate::engine::is_pad(*id));
                        }
                        if self.keeps_wires && !self.holds_pins() {
                            self.selection.retain(|id| !crate::engine::is_piece(*id) || crate::engine::is_sheet_field(*id));
                        }
                        Phase::Carry { from, to: at, drag: self.keeps_wires, picked: false, copy: false }
                    }
                    None => Phase::Marquee { from: grabbed, to: raw, mods },
                };
            }
            Phase::Marquee { to, .. } => *to = raw,
            Phase::Carry { to, .. } => *to = at,
            Phase::Shape { from, to, .. } if to.is_some() || dist(*from, at) > threshold => *to = Some(at),
            _ => {}
        }
    }

    /// Left button down. `raw` is the pointer for picking, `at` the same point on the grid.
    pub fn down(&mut self, raw: XY, at: XY, clicks: usize, mods: Mods, doc: &mut dyn Picker) -> Vec<Edit> {
        self.grabbed = raw;
        self.point(at);
        self.in_order();
        if let Phase::Turning(turn) = &mut self.phase {
            turn.click(raw);
            return self.end_turn();
        }
        if let Phase::Carry { picked: true, .. } = self.phase {
            // The first click of the two put the one before down and took this one up.
            if clicks > 1 && self.each.as_ref().is_some_and(|e| e.next > 1) {
                self.cancel();
                return vec![];
            }
            // As in KiCad, Ctrl puts a block down where it has no room.
            if !mods.ctrl && self.has_hold().is_some_and(|h| h.block().is_some()) && self.dragged.as_ref().is_some_and(|d| !d.clear) {
                doc.refuse(BLOCK_BLOCKED);
                return vec![];
            }
            return self.drop_carried();
        }
        if let Phase::Paste { text, from, .. } = &self.phase {
            let d = sub(at, *from);
            let edit = Edit::Paste { text: text.to_string(), from: *from, to: at, numbers: None };
            self.phase = Phase::Idle;
            // `KicadBloodPane::apply` gives what follows the new items.
            return [edit].into_iter().chain(Self::untwist(self.twist.take(), &[], &[], d)).collect();
        }
        if matches!(self.phase, Phase::Lead { .. }) {
            return self.finish();
        }
        if let Phase::Part { bends, slice, .. } = &mut self.phase {
            if bends.last() != Some(&at) {
                bends.push(at);
            }
            // The rest of a broken wire goes on bending until a double click.
            return if *slice || clicks > 1 { self.finish() } else { vec![] };
        }
        if clicks > 1 && matches!(self.phase, Phase::Pairing { .. }) {
            if self.pair_lead.as_ref().is_some_and(|l| !l.clear) {
                doc.refuse(PAIR_BLOCKED);
                return vec![];
            }
            self.pair_lead = None;
            return self.finish();
        }
        if clicks > 1 && matches!(self.phase, Phase::Path { .. } | Phase::Routing { .. }) && !matches!(self.mode, Mode::Dimension(_)) {
            // The first click of the two was refused: the route so far stays, and so does the reason.
            if matches!(self.phase, Phase::Routing { .. }) && self.way != Way::Free && self.lead.as_ref().is_some_and(|l| !l.clear) {
                doc.refuse(BLOCKED);
                return vec![];
            }
            return self.finish();
        }
        match self.mode.clone() {
            Mode::Select => {
                let held = if mods == Mods::default() { self.grip_at(raw, doc.reach()) } else { None };
                self.phase = match held {
                    Some(grip) => {
                        self.grip = Some(grip);
                        Phase::Shape { grip, from: raw, to: None }
                    }
                    None => {
                        let hit = doc.hit(raw);
                        // With pads among them the selection goes as their footprints.
                        let pads = self.selection.iter().any(|id| crate::engine::is_pad(*id));
                        let all = hit.is_some_and(|id| pads && self.selection.contains(&id));
                        let pulls = doc.workable(if all { self.ids() } else { hit.into_iter().collect() });
                        Phase::Pressed { at, hit, with: doc.whole(hit.into_iter().collect()), pulls, mods }
                    }
                };
                vec![]
            }
            Mode::Unfold { net, at: from, label } => {
                if !matches!(self.phase, Phase::Path { .. }) || label.is_none() {
                    self.phase = Phase::Path { points: vec![self.out_of(from)] };
                    self.mode = Mode::Unfold { net, at: from, label: Some(at) };
                }
                self.add_vertex(at);
                if doc.connects(at) { self.finish() } else { vec![] }
            }
            Mode::Wire { .. } => {
                let started = matches!(self.phase, Phase::Path { .. });
                self.add_vertex(at);
                if started && doc.connects(at) { self.finish() } else { vec![] }
            }
            Mode::Pair => self.pair_down(raw, doc),
            Mode::Tune => {
                self.guide(raw, doc);
                match self.tuned.take() {
                    None => doc.refuse("Click a track"),
                    Some(Tuned { why: Some(why), .. }) => doc.refuse(&why),
                    Some(Tuned { mate: Some(m), track, points, .. }) => {
                        return vec![Edit::ReshapePair { ids: [track, m.track], points: [points, m.points] }];
                    }
                    Some(t) => return vec![Edit::Reshape { id: t.track, points: t.points }],
                }
                vec![]
            }
            Mode::Route => {
                if matches!(self.phase, Phase::Routing { .. }) {
                    self.guide(raw, doc);
                    let lead = self.lead.take().unwrap_or_default();
                    if !lead.clear && self.way != Way::Free {
                        doc.refuse(BLOCKED);
                        self.lead = Some(lead);
                        return vec![];
                    }
                    let joined = lead.joined;
                    if let Phase::Routing { legs, .. } = &mut self.phase {
                        legs.last_mut().expect("a route has a leg").points.extend(lead.points);
                    }
                    if joined {
                        return self.finish();
                    }
                    self.guide(raw, doc);
                } else if let Some(start) = doc.route_start(raw, at, &self.layer) {
                    if !self.own_sizes {
                        let r = &mut self.rules;
                        r.width = start.width.unwrap_or(r.width);
                        r.via_size = start.via_size.unwrap_or(r.via_size);
                        r.via_drill = start.via_drill.unwrap_or(r.via_drill);
                    }
                    self.rules.micro = start.micro.unwrap_or(self.rules.micro);
                    self.net = start.net;
                    self.layer = start.layer.clone();
                    let leg = Leg { layer: start.layer, points: vec![start.at] };
                    self.phase = Phase::Routing { legs: vec![leg], vias: vec![], spans: vec![] };
                    self.guide(raw, doc);
                }
                vec![]
            }
            Mode::Zone | Mode::ZoneFrom { .. } | Mode::Graphic(GraphicKind::Poly) => {
                let closes = matches!(&self.phase, Phase::Path { points } if points.len() > 2 && same(points[0], at));
                if closes {
                    return self.finish();
                }
                self.add_vertex(at);
                vec![]
            }
            Mode::Graphic(GraphicKind::Arc) => {
                let picked = match &self.phase {
                    Phase::Path { points } => points.clone(),
                    _ => vec![],
                };
                match picked[..] {
                    [center, start] => match arc_through(center, start, at, self.straight_first) {
                        Some([a, m, b]) => {
                            self.phase = Phase::Idle;
                            let shape = Graphic::Arc(a, m, b);
                            vec![Edit::Graphic { layer: self.layer.clone(), width: self.graphic_width, shape }]
                        }
                        None => vec![],
                    },
                    _ => {
                        self.add_vertex(at);
                        vec![]
                    }
                }
            }
            Mode::Sheet { name, file } => {
                let Phase::Path { points } = &self.phase else {
                    self.phase = Phase::Path { points: vec![at] };
                    return vec![];
                };
                let from = points[0];
                if same(from, at) {
                    return vec![];
                }
                self.phase = Phase::Idle;
                let corner = [from[0].min(at[0]), from[1].min(at[1])];
                vec![Edit::Sheet { at: corner, size: [(from[0] - at[0]).abs(), (from[1] - at[1]).abs()], name, file, pages: vec![] }]
            }
            Mode::SheetPin { left } => left.into_iter().take(1).map(|(name, shape)| Edit::SheetPin { at, name, shape }).collect(),
            Mode::Plate(Plate::Point, _) => vec![self.plate(Plate::Point, String::new(), [at; 2])],
            Mode::Plate(Plate::Barcode, text) => {
                let half = BARCODE / 2.;
                vec![self.plate(Plate::Barcode, text, [[at[0] - half, at[1] - half], [at[0] + half, at[1] + half]])]
            }
            Mode::Plate(what, text) => {
                let Phase::Path { points } = &self.phase else {
                    self.phase = Phase::Path { points: vec![at] };
                    return vec![];
                };
                let from = points[0];
                if same([from[0], 0.], [at[0], 0.]) || same([0., from[1]], [0., at[1]]) {
                    return vec![];
                }
                self.phase = Phase::Idle;
                vec![self.plate(what, text, [from, at])]
            }
            Mode::Graphic(GraphicKind::EllipseArc) => {
                let mut points = if let Phase::Path { points } = &self.phase { points.clone() } else { vec![] };
                if let [a, b, start] = points[..] {
                    self.phase = Phase::Idle;
                    let shape = Graphic::Ellipse(part(Oval::between(a, b), start, at));
                    return vec![Edit::Graphic { layer: self.layer.clone(), width: self.graphic_width, shape }];
                }
                if points.len() == 1 && (0..2).any(|i| (points[0][i] - at[i]).abs() < 1e-6) {
                    return vec![];
                }
                points.push(at);
                self.phase = Phase::Path { points };
                vec![]
            }
            Mode::Graphic(GraphicKind::Curve) => {
                let mut points = if let Phase::Path { points } = &self.phase { points.clone() } else { vec![] };
                match points[..] {
                    [start, _] if same(start, at) => return vec![],
                    [start, first, end] => {
                        // The next one goes on from here, bent the way this one ends.
                        self.phase = Phase::Path { points: vec![end, at] };
                        let shape = Graphic::Curve([start, first, across(end, at), end]);
                        return vec![Edit::Graphic { layer: self.layer.clone(), width: self.graphic_width, shape }];
                    }
                    _ => points.push(at),
                }
                self.phase = Phase::Path { points };
                vec![]
            }
            Mode::Graphic(kind) => {
                let Phase::Path { points } = &self.phase else {
                    self.phase = Phase::Path { points: vec![at] };
                    return vec![];
                };
                let from = points[0];
                if same(from, at) || kind == GraphicKind::Ellipse && (0..2).any(|i| (from[i] - at[i]).abs() < 1e-6) {
                    return vec![];
                }
                let shape = match kind {
                    GraphicKind::Ellipse => Graphic::Ellipse(Oval::between(from, at)),
                    GraphicKind::Line => Graphic::Line(from, at),
                    GraphicKind::Rect => Graphic::Rect(from, at),
                    _ => Graphic::Circle(from, dist(from, at)),
                };
                // A line carries on from its end, as KiCad's does.
                self.phase = if kind == GraphicKind::Line { Phase::Path { points: vec![at] } } else { Phase::Idle };
                vec![Edit::Graphic { layer: self.layer.clone(), width: self.graphic_width, shape }]
            }
            Mode::Dimension(kind) => {
                let mut points = if let Phase::Path { points } = &self.phase { points.clone() } else { vec![] };
                // Twice the same point measures nothing.
                if points.len() == 1 && same(points[0], at) {
                    return vec![];
                }
                if points.len() < if kind.barred() { 2 } else { 1 } {
                    points.push(at);
                    self.phase = Phase::Path { points };
                    return vec![];
                }
                let shape = self.dimension(at);
                self.phase = Phase::Idle;
                shape.filter(|d| !d.flat()).map(|d| Edit::Dimension { layer: self.layer.clone(), shape: Box::new(d) }).into_iter().collect()
            }
            Mode::Measure => {
                self.phase = match &self.phase {
                    Phase::Path { points } if points.len() == 1 => Phase::Path { points: vec![points[0], at] },
                    _ => Phase::Path { points: vec![at] },
                };
                vec![]
            }
            Mode::Stack(stack) => self.stack_down(*stack, raw, at, mods, doc),
            Mode::Via if !doc.via_fits(self, at, None) && self.way != Way::Free => {
                doc.refuse("A via does not fit here");
                vec![]
            }
            Mode::Via => vec![Edit::Route {
                keep_loops: false,
                shove: false,
                legs: vec![],
                vias: vec![at],
                spans: vec![],
                width: self.rules.width,
                via_size: self.rules.via_size,
                via_drill: self.rules.via_drill,
            }],
            Mode::Junction
            | Mode::NoConnect
            | Mode::BusEntry
            | Mode::Text(_)
            | Mode::Label { .. }
            | Mode::Inside { .. }
            | Mode::PlaceSymbol(_)
            | Mode::PlaceUnit { .. }
            | Mode::PlaceFootprint(_) => self.placed(at),
        }
    }
    /// What a click at `at` puts there, when the tool in hand is one that places something whole.
    /// A new part that is turned over is put there as it comes, and turned then.
    pub fn placed(&self, at: XY) -> Vec<Edit> {
        let over = (self.over && matches!(self.mode, Mode::PlaceSymbol(_) | Mode::PlaceFootprint(_))).then(|| self.lies([0.; 2]));
        self.placing(at).into_iter().chain(Self::untwist(over, &[], &[], at)).collect()
    }
    /// The next part is to lie as this one does.
    pub fn lie_like(&mut self, part: &crate::engine::Unit) {
        (self.over, self.angle) = (part.over, if part.over { (-part.angle).rem_euclid(360.) } else { part.angle });
    }
    fn placing(&self, at: XY) -> Option<Edit> {
        let angle = if self.over && self.mode.puts_parts() { 0. } else { self.angle };
        Some(match self.mode.clone() {
            Mode::Junction => Edit::Junction { at },
            Mode::NoConnect => Edit::NoConnect { at },
            Mode::Text(text) => Edit::Text { layer: self.layer.clone(), at, text, height: self.text_height, pen: Some(self.pen()) },
            Mode::BusEntry => Edit::BusEntry { at, size: bus_entry(self.angle) },
            Mode::Label { text, kind } => Edit::Label { at, text, kind, turn: self.angle, shape: String::new() },
            Mode::Inside { left } => {
                let (text, shape) = left.into_iter().next()?;
                Edit::Label { at, text, kind: LabelKind::Hier, turn: self.angle, shape }
            }
            Mode::Unfold { net, .. } => Edit::Label { at, text: net, kind: LabelKind::Local, turn: self.angle, shape: String::new() },
            Mode::PlaceSymbol(lib_id) => Edit::PlaceSymbol { lib_id, at, angle, numbers: None, part: self.part.clone() },
            Mode::PlaceUnit { like, unit, .. } => {
                // A flip after a turn is the same as the turn the other way after the flip.
                let angle = if self.over { (-self.angle).rem_euclid(360.) } else { self.angle };
                Edit::PlaceUnit { like, unit, at, angle, over: self.over }
            }
            Mode::PlaceFootprint(lib_id) => Edit::PlaceFootprint { lib_id, at, angle },
            _ => return None,
        })
    }

    /// Left button up.
    pub fn up(&mut self, at: XY, doc: &mut dyn Picker) -> Vec<Edit> {
        self.cursor = at;
        match self.phase.clone() {
            Phase::Pressed { hit, with, mods, .. } => {
                self.phase = Phase::Idle;
                let ready = self.self_starting && self.mode == Mode::Select && mods == Mods::default();
                if let Some((from, starts)) = hit.filter(|_| ready).and_then(|id| doc.loose_end(id, self.grabbed, at)) {
                    self.selection.clear();
                    self.set_mode(match starts {
                        Starts::Line => Mode::Graphic(GraphicKind::Line),
                        other => Mode::Wire { bus: other == Starts::Bus },
                    });
                    self.once = true;
                    self.phase = Phase::Path { points: vec![from] };
                    return vec![];
                }
                self.select(with, mods);
                vec![]
            }
            Phase::Marquee { from, to, mods } => {
                self.phase = Phase::Idle;
                // Left to right takes what is inside, right to left what it touches.
                let found = doc.within(normal(from, to), to[0] < from[0]);
                let found = doc.whole(found);
                self.select(found, mods);
                vec![]
            }
            Phase::Carry { picked: false, .. } => self.drop_carried(),
            Phase::Shape { grip, to, .. } => {
                self.phase = Phase::Idle;
                let Some((to, (id, was))) = to.zip(self.shaped()) else { return vec![] };
                let figure = was.figure.moved(grip, to);
                if figure == was.figure { vec![] } else { vec![Edit::Redraw { id: *id, figure, also: None }] }
            }
            _ => vec![],
        }
    }

    /// The selected zone or drawing with points to take hold of.
    fn shaped(&self) -> Option<&(u64, Drawn)> {
        self.figure.as_ref().filter(|f| self.mode == Mode::Select && self.selection.len() == 1 && self.selection.contains(&f.0))
    }
    /// Its points that are far enough apart, at this scale, to tell them from the item itself.
    fn grips(&self, reach: f64) -> Vec<(Grip, XY)> {
        let Some((_, drawn)) = self.shaped() else { return vec![] };
        spread(drawn.figure.grips(), reach)
    }
    pub fn on_grip(&self, at: XY, reach: f64) -> bool {
        self.grip_at(at, reach).is_some()
    }
    fn grip_at(&self, at: XY, reach: f64) -> Option<Grip> {
        let shown = self.grips(reach);
        self.shaped()?.1.figure.grip_at(at, reach).filter(|g| shown.iter().any(|s| s.0 == *g))
    }
    /// A new corner beside the cursor; a line or an arc falls in two.
    pub fn add_corner(&mut self) -> Result<Vec<Edit>, String> {
        let (id, drawn) = self.shaped().ok_or("Select a zone or a drawing first")?;
        let (figure, also) = drawn.figure.with_corner(self.cursor).ok_or("Only outlines, lines and arcs take another corner")?;
        Ok(vec![Edit::Redraw { id: *id, figure, also }])
    }
    /// Without the corner under the cursor, or else the one last taken hold of.
    pub fn remove_corner(&mut self, reach: f64) -> Result<Vec<Edit>, String> {
        let (id, drawn) = self.shaped().ok_or("Select a zone or an outline first")?;
        let is_corner = |g: &Grip| matches!(g, Grip::Corner(..));
        let grip = self.grip_at(self.cursor, reach).filter(is_corner).or(self.grip.filter(is_corner));
        let grip = grip.ok_or("Point at the corner to remove")?;
        let edit = match drawn.figure.without(grip).ok_or("Only the corners of an outline can be removed")? {
            Left::Figure(figure) => Edit::Redraw { id: *id, figure, also: None },
            Left::Nothing => Edit::Delete { ids: vec![*id] },
        };
        self.grip = None;
        Ok(vec![edit])
    }
    pub fn set_figure(&mut self, figure: Option<(u64, Drawn)>) {
        if self.figure.as_ref().map(|f| f.0) != figure.as_ref().map(|f| f.0) {
            self.grip = None;
        }
        self.figure = figure;
    }

    fn drop_carried(&mut self) -> Vec<Edit> {
        let Phase::Carry { from, drag, copy, .. } = std::mem::replace(&mut self.phase, Phase::Idle) else {
            return vec![];
        };
        let (held, dragged, twist) = (self.held.take().flatten(), self.dragged.take(), self.twist.take());
        let pulled = self.pulled.take();
        if held.is_some_and(|h| h.block().is_none()) && !copy {
            let edit = dragged.map(|d| Edit::DragTrack { ids: self.ids(), from: self.grabbed, to: d.aim, way: self.way, free: self.free, alone: self.alone });
            return edit.into_iter().collect();
        }
        let ids = if twist.is_some_and(|t| t.swaps > 0) { self.in_order() } else { self.ids() };
        let delta = sub(self.cursor, from);
        self.carry_next();
        // On a sheet the wires follow what turned, and what came along turned with it.
        let turned = twist.filter(|t| self.keeps_wires && drag && !copy && (t.over || t.turn != 0.));
        let all = pulled.filter(|_| turned.is_some()).map_or_else(|| ids.clone(), |p| p.ids);
        // Places are changed last then, as the wires are laid to where the pins are before that.
        let swaps = twist.filter(|_| turned.is_some()).map_or(0, |t| t.swaps);
        let then = Self::untwist(twist.map(|t| Twist { swaps: t.swaps - swaps, ..t }), &ids, &all, delta);
        let last = (0..swaps).map({
            let ids = ids.clone();
            move |_| Edit::SwapPlaces { ids: ids.clone() }
        });
        let first = match (copy, drag) {
            (true, _) => Some(Edit::Duplicate { ids, delta, numbers: None }),
            _ if turned.is_some() => turned.map(|t| Edit::DragTurned { ids, delta, about: t.about, over: t.over, turn: t.turn }),
            _ if same(delta, [0.; 2]) => None,
            (_, true) => Some(Edit::Drag { ids, delta }),
            _ => Some(Edit::Move { ids, delta }),
        };
        first.into_iter().chain(then).chain(last).collect()
    }

    fn add_vertex(&mut self, at: XY) {
        let ortho = matches!(self.mode, Mode::Wire { .. } | Mode::Unfold { .. });
        let flip = self.straight_first;
        if let Phase::Path { points } = &mut self.phase {
            let last = *points.last().expect("a path has a start");
            if ortho {
                points.extend(elbow90(last, at, flip));
            } else if !same(last, at) {
                points.push(at);
            }
        } else {
            self.phase = Phase::Path { points: vec![at] };
        }
    }

    /// Where the entry on a bus at `at` ends, which is on the side of the cursor.
    fn out_of(&self, at: XY) -> XY {
        let [x, y] = sub(self.cursor, at);
        [at[0] + if x < 0. { -2.54 } else { 2.54 }, at[1] + if y < 0. { -2.54 } else { 2.54 }]
    }

    /// Double click, Enter or End: commit what is drawn. The tool stays in hand.
    pub fn finish(&mut self) -> Vec<Edit> {
        let done = self.finished();
        self.leave_once();
        done
    }
    fn finished(&mut self) -> Vec<Edit> {
        if self.each.is_some() {
            self.cancel();
            return vec![];
        }
        match (std::mem::replace(&mut self.phase, Phase::Idle), &self.mode) {
            (Phase::Part { ids, at, bends, slice, .. }, _) => match bends[..] {
                [] => vec![],
                [to, ref more @ ..] => vec![Edit::BreakWires { ids, at, to, more: more.to_vec(), slice }],
            },
            (Phase::Lead { spots, step }, _) => {
                let delta = self.led_by(&spots, step);
                let none = crate::engine::leads(&spots, delta, step).iter().all(Vec::is_empty);
                if none { vec![] } else { vec![Edit::PutOn { spots, what: PutOn::Wires { delta, step } }] }
            }
            (Phase::Path { points }, Mode::Unfold { net, at, label: Some(label) }) => {
                let done = Edit::Unfold { at: *at, size: sub(points[0], *at), net: net.clone(), label: *label, turn: self.angle, points: simplify(&points) };
                // The next wire starts wherever it is clicked.
                self.mode = Mode::Wire { bus: false };
                vec![done]
            }
            (Phase::Path { points }, Mode::Wire { bus }) => {
                let points = simplify(&points);
                if points.len() < 2 { vec![] } else { vec![Edit::Wire { points, bus: *bus }] }
            }
            (Phase::Path { points }, Mode::Zone | Mode::ZoneFrom { .. } | Mode::Graphic(GraphicKind::Poly)) => {
                let points = simplify(&points);
                if points.len() < 3 {
                    return vec![];
                }
                let layer = self.layer.clone();
                vec![match self.mode {
                    Mode::Zone => {
                        // Layers ticked for copper do not count on another one, nor the other way round.
                        let mut spec = self.zone.clone();
                        spec.layers.retain(|l| *l != layer && l.ends_with(".Cu") == layer.ends_with(".Cu"));
                        Edit::Zone { layer, points, spec }
                    }
                    Mode::ZoneFrom { id, cut: true } => Edit::CutZone { id, points },
                    Mode::ZoneFrom { id, .. } => Edit::CopyZone { id, delta: [0.; 2], points: Some(points), layer: None },
                    _ => {
                        let shape = if self.fill_polygon && layer == NOTES { Graphic::FilledPoly(points) } else { Graphic::Poly(points) };
                        Edit::Graphic { layer, width: self.graphic_width, shape }
                    }
                }]
            }
            (Phase::Pairing { legs, mut drawn, vias, spans, .. }, _) => {
                self.pair_lead = None;
                let last = legs.last().expect("a pair has a leg");
                let pitch = self.pair_sizes().pitch();
                if drawn.len() < legs.len() {
                    // It stops at the last corner.
                    drawn.extend(last.traces(&last.corners, None, pitch));
                }
                if drawn.is_empty() {
                    return vec![];
                }
                let halves = [0, 1].map(|i| Half {
                    legs: legs.iter().zip(&drawn).map(|(l, t)| Leg { layer: l.layer.clone(), points: t[i].clone() }).collect(),
                    vias: vias.iter().map(|v| v[i]).collect(),
                    spans: if spans.iter().any(Option::is_some) { spans.clone() } else { vec![] },
                });
                let r = &self.rules;
                vec![Edit::RoutePair { halves, width: r.pair_width, via_size: r.via_size, via_drill: r.via_drill, keep_loops: self.keep_loops, shove: self.way == Way::Shove }]
            }
            (Phase::Routing { mut legs, vias, spans }, _) => {
                for leg in &mut legs {
                    leg.points = simplify(&leg.points);
                }
                legs.retain(|l| l.points.len() > 1);
                if legs.is_empty() && vias.is_empty() {
                    return vec![];
                }
                vec![Edit::Route {
                    keep_loops: self.keep_loops, shove: self.way == Way::Shove,
                    legs,
                    vias,
                    spans: if spans.iter().any(Option::is_some) { spans } else { vec![] },
                    width: self.rules.width,
                    via_size: self.rules.via_size,
                    via_drill: self.rules.via_drill,
                }]
            }
            _ => vec![],
        }
    }

    /// The dimension being drawn, with its next point at `to`.
    fn dimension(&self, to: XY) -> Option<Dimension> {
        let (Mode::Dimension(kind), Phase::Path { points }) = (&self.mode, &self.phase) else { return None };
        let new = self.dimensions.start(*kind, &self.layer, *points.first()?);
        Some(match points.get(1) {
            Some(end) => new.drawn(*end, Some(to)),
            None => new.drawn(to, None),
        })
    }
    /// Whether a click means a point of something drawn rather than the grid.
    pub fn takes_points(&self) -> bool {
        let dragged = matches!((&self.phase, &self.figure), (Phase::Shape { .. }, Some((_, d))) if matches!(d.figure, Figure::Dimension(_)));
        dragged || matches!(self.mode, Mode::Dimension(_) | Mode::Measure)
    }
    /// Distance and angle for the status bar while measuring.
    pub fn measured(&self) -> Option<(f64, f64)> {
        let (Mode::Measure, Phase::Path { points }) = (&self.mode, &self.phase) else { return None };
        let [dx, dy] = sub(*points.get(1).unwrap_or(&self.cursor), points[0]);
        Some((dx.hypot(dy), (-dy).atan2(dx).to_degrees()))
    }

    fn handles(&self, held: Option<(Grip, XY)>, reach: f64) -> Vec<Item> {
        discs(&held.map_or_else(|| self.grips(reach), |h| vec![h]), self.grip, reach)
    }

    /// Preview for `Scene::overlay`. `scene` is for ghosts of what is being moved;
    /// `color` gives a layer's RRGGBBAA.
    pub fn preview(&self, scene: &Scene, px_per_mm: f64, color: &dyn Fn(&str) -> u32) -> Vec<Item> {
        let mut out = self.tethers(scene, px_per_mm);
        out.extend(self.sketch(scene, px_per_mm, color));
        out
    }
    /// A line from each selected text of a footprint to where the footprint stands, as in KiCad also from all those of a
    /// selected footprint. It follows what is moved or turned.
    fn tethers(&self, scene: &Scene, px_per_mm: f64) -> Vec<Item> {
        if self.selection.is_empty() || scene.tethers.is_empty() {
            return vec![];
        }
        let goes = |p: XY| match &self.phase {
            Phase::Carry { from, .. } if self.has_hold().is_some() => {
                let d = self.dragged.as_ref().map_or([0.; 2], |lead| sub(lead.to, *from));
                [p[0] + d[0], p[1] + d[1]]
            }
            Phase::Carry { from, to, .. } => {
                let (p, d) = (self.twist.map_or(p, |t| t.point(p)), sub(*to, *from));
                [p[0] + d[0], p[1] + d[1]]
            }
            Phase::Turning(turn) => super::library::spin(p, turn.pivot, turn.delta()),
            _ => p,
        };
        let held = scene.held(&self.selection.iter().copied().collect());
        let items = scene.items();
        scene.tethers.iter().filter_map(|t| {
            let (i, item) = (t.shape as usize, items.get(t.shape as usize)?);
            if !held.has(i, item) || !scene.shows(i) {
                return None;
            }
            let ends = [goes(t.text), if self.selection.contains(&item.id) { goes(t.home) } else { t.home }];
            (ends[0] != ends[1]).then(|| Item { id: 0, layer: i32::MAX, color: TETHER, shape: Shape::Line(ends[0], ends[1], 1. / px_per_mm.max(1e-6)) })
        }).collect()
    }
    fn sketch(&self, scene: &Scene, px_per_mm: f64, color: &dyn Fn(&str) -> u32) -> Vec<Item> {
        let items = scene.items();
        let chosen = || scene.among(&self.selection.iter().copied().collect()).map(|(_, i)| i).collect::<Vec<_>>();
        const HINT: u32 = 0x8ab4f8ff;
        let hair = 1. / px_per_mm.max(1e-6);
        let item = |color, shape| Item { id: 0, layer: i32::MAX, color, shape };
        let run = |points: &[XY], width: f64, color: u32| -> Vec<Item> {
            points.windows(2).map(|p| item(color, Shape::Line(p[0], p[1], width))).collect()
        };
        let dot = |at: XY, size: f64, drill: f64, ring: u32| [item(ring, Shape::Circle(at, size / 2., 0.)), item(0x10161eff, Shape::Circle(at, drill / 2., 0.))];
        // A via of a route. For one that joins only some layers, a ring in the colour of either end tells which.
        let barrel = |at: XY, span: Option<&Span>| {
            let (size, drill) = span.map_or((self.rules.via_size, self.rules.via_drill), |s| (s.size, s.drill));
            let ring = (size - drill) / 6.;
            let mut out = vec![item(0xe3b72eff, Shape::Circle(at, size / 2., 0.))];
            out.extend(span.map(|s| item(color(&s.ends[0]), Shape::Circle(at, size / 2. - ring / 2., ring))));
            out.extend(span.map(|s| item(color(&s.ends[1]), Shape::Circle(at, drill / 2. + ring / 2., ring))));
            out.push(item(0x10161eff, Shape::Circle(at, drill / 2., 0.)));
            out
        };
        let giving_way = |p: &Pushed| {
            // In one stroke: the round ends of short ones would show through one another.
            let shape = match p.mid {
                Some(mid) => super::library::arc_through(p.from, mid, p.to, p.width),
                None if p.from == p.to => Shape::Circle(p.from, p.width / 2., 0.),
                None => Shape::Line(p.from, p.to, p.width),
            };
            item((color(&p.layer) & !0xff) | 0xb0, shape)
        };
        let boxed = |[x, y, r, b]: Rect, color| run(&[[x, y], [r, y], [r, b], [x, b], [x, y]], hair, color);
        match &self.phase {
            Phase::Idle if self.mode == Mode::Tune => self.tuned.iter().flat_map(|t| {
                // Yellow while something is still missing.
                let color = if t.reached() { (color(&t.layer) & !0xff) | 0xd0 } else { 0xffe14dff };
                let mut out = run(&t.points, t.width, color);
                out.extend(t.mate.iter().flat_map(|m| run(&m.points, m.width, color)));
                out
            }).collect(),
            Phase::Idle if self.start.is_some() && self.mode == Mode::Select => self.start.iter().map(|&(at, starts)| {
                let name = match starts {
                    Starts::Wire => "Wires",
                    Starts::Bus => "Buses",
                    Starts::Line => "Notes",
                };
                item(color(name), Shape::Circle(at, 7. * hair, 1.5 * hair))
            }).collect(),
            Phase::Idle | Phase::Path { .. } if self.seen && matches!(self.mode, Mode::Unfold { .. }) => {
                let Mode::Unfold { at, label, .. } = &self.mode else { return vec![] };
                let (mut path, label) = match (&self.phase, label) {
                    (Phase::Path { points }, Some(label)) => (points.clone(), *label),
                    _ => (vec![self.out_of(*at)], self.cursor),
                };
                path.extend(elbow90(*path.last().expect("it has a start"), self.cursor, self.straight_first));
                path.insert(0, *at);
                let mut out = run(&path, 0.1524, color("Wires"));
                out.extend(self.ghost.iter().map(|i| Item { id: 0, shape: shifted(&i.shape, label), color: (i.color & !0xff) | 0xb0, ..*i }));
                out
            }
            Phase::Idle if self.seen && matches!(self.mode, Mode::Stack(_)) => {
                let Mode::Stack(stack) = &self.mode else { return vec![] };
                let s = self.sized((**stack).clone(), Some(self.rules.micro));
                dot(self.cursor, s.size, s.drill, 0xe3b72eb0).to_vec()
            }
            Phase::Idle if self.seen && !self.ghost.is_empty() && self.placing(self.cursor).is_some() => {
                self.ghost.iter().map(|i| Item { id: 0, shape: shifted(&i.shape, self.cursor), color: (i.color & !0xff) | 0xb0, ..*i }).collect()
            }
            Phase::Idle if self.seen && matches!(self.mode, Mode::Plate(Plate::Point, _)) => {
                let ([x, y], r, shade) = (self.cursor, POINT / 2., color(&self.layer));
                vec![
                    item(shade, Shape::Line([x - r, y - r], [x + r, y + r], hair)),
                    item(shade, Shape::Line([x + r, y - r], [x - r, y + r], hair)),
                    item(shade, Shape::Circle([x, y], r / 2., hair)),
                ]
            }
            Phase::Idle if self.seen && matches!(self.mode, Mode::Plate(Plate::Barcode, _)) => {
                let ([x, y], half) = (self.cursor, BARCODE / 2.);
                boxed([x - half, y - half, x + half, y + half], color(&self.layer))
            }
            Phase::Idle | Phase::Pressed { .. } => self.handles(None, 5. * hair),
            Phase::Shape { grip, to, .. } => {
                let Some((_, was)) = self.shaped() else { return vec![] };
                let mut out = vec![];
                if let Some(to) = to {
                    let new = was.figure.moved(*grip, *to);
                    let shade = if new.crosses() || new.flat() { 0xffe14dff } else { (color(&was.layer) & !0xff) | 0xd0 };
                    if let Figure::Dimension(d) = &new {
                        out.extend(said(d).map(|s| item(shade, s)));
                    }
                    out.extend(new.lines().iter().flat_map(|l| run(l, was.width.max(1.5 * hair), shade)));
                }
                out.extend(self.handles(to.map(|to| (*grip, to)), 5. * hair));
                out
            }
            Phase::Marquee { from, to, .. } => {
                boxed(normal(*from, *to), if to[0] < from[0] { 0x81c995ff } else { HINT })
            }
            Phase::Carry { .. } if self.has_hold().is_some() => {
                let Some(lead) = &self.dragged else { return vec![] };
                let block = self.has_hold().and_then(|h| h.block());
                let shade = |layer: &str| if lead.clear { color(layer) } else { 0xffe14dff };
                let mut out: Vec<Item> = lead.runs.iter().flat_map(|(layer, width, points)| run(points, *width, shade(layer))).collect();
                if let (Some(ids), Phase::Carry { from, .. }) = (block, &self.phase) {
                    let (d, ids) = (sub(lead.to, *from), ids.iter().collect::<std::collections::HashSet<_>>());
                    let tint = |c: u32| if lead.clear { (c & !0xff) | 0xb0 } else { 0xffe14db0 };
                    // Texts of other footprints that are selected too go along.
                    let along = chosen().into_iter().filter(|i| !ids.contains(&i.id));
                    out.extend(items.iter().filter(|i| ids.contains(&i.id)).chain(along).map(|i| Item { id: 0, shape: shifted(&i.shape, d), color: tint(i.color), ..*i }));
                }
                out.extend(lead.vias.iter().map(|(at, size)| item(0xd0d0d0c0, Shape::Circle(*at, size / 2., 0.))));
                out.extend(lead.pushed.iter().map(giving_way));
                out
            }
            Phase::Carry { from, to, drag, .. } => {
                let d = sub(*to, *from);
                let pulled = self.pulled.as_ref().filter(|_| *drag);
                let mut out: Vec<Item> = pulled
                    .into_iter()
                    .flat_map(|p| p.wires(Swing { twist: self.twist, delta: d }))
                    .flat_map(|(bus, path)| run(&path, if bus { 0.3 } else { 0.1524 }, color(if bus { "Buses" } else { "Wires" })))
                    .collect();
                let along: std::collections::HashSet<u64> = pulled.iter().flat_map(|p| &p.ids).copied().collect();
                match self.pulled.as_ref().and_then(|p| p.pins.as_ref()) {
                    Some(pins) => {
                        for (pin, (at, side)) in pins.pins.iter().zip(pins.slid(d)) {
                            let turn = side.angle() - pin.side.angle();
                            let own = scene.pieces.iter().filter(|p| p.1 == pin.id).filter_map(|p| items.get(p.0 as usize));
                            out.extend(own.map(|i| Item { id: 0, shape: shifted(&upright(&i.shape, pin.at, turn, pin.side.flat()), sub(at, pin.at)), color: (i.color & !0xff) | 0xb0, ..*i }));
                        }
                    }
                    None => out.extend(self.held_shapes(chosen().into_iter(), d)),
                }
                // What comes along on the wires turns too, but does not change places.
                let along = items.iter().filter(|i| along.contains(&i.id) && !self.selection.contains(&i.id));
                out.extend(along.map(|i| Item { id: 0, shape: self.twisted_shape(&i.shape, d), color: (i.color & !0xff) | 0xb0, ..*i }));
                out
            }
            Phase::Turning(turn) => {
                let (pivot, by) = (turn.pivot, turn.delta());
                let mut out: Vec<Item> = chosen()
                    .into_iter()
                    .map(|i| Item { id: 0, shape: rotation::turned(&i.shape, pivot, by), color: (i.color & !0xff) | 0xb0, ..*i })
                    .collect();
                let [from, to] = turn.rays();
                let long = turn.reach().max(48. * hair);
                let end = |angle: f64| super::library::spin([pivot[0] + long, pivot[1]], pivot, angle);
                // Where it began is dashed.
                let (first, n) = (end(from), (long / (12. * hair)).ceil().clamp(1., 400.));
                let along = |t: f64| [0, 1].map(|i| pivot[i] + (first[i] - pivot[i]) * t);
                out.extend((0..n as usize).map(|i| item(HINT, Shape::Line(along(i as f64 / n), along((i as f64 + 0.5) / n), hair))));
                out.push(item(HINT, Shape::Line(pivot, end(to), hair)));
                let arm = 7. * hair;
                out.push(item(HINT, Shape::Line([pivot[0] - arm, pivot[1]], [pivot[0] + arm, pivot[1]], hair)));
                out.push(item(HINT, Shape::Line([pivot[0], pivot[1] - arm], [pivot[0], pivot[1] + arm], hair)));
                if by != 0. {
                    out.push(item(HINT, Shape::Arc(pivot, 32. * hair, from, by, hair)));
                }
                out
            }
            Phase::Paste { shapes, from, .. } => {
                self.held_shapes(shapes.iter(), sub(self.cursor, *from)).collect()
            }
            Phase::Lead { spots, step } => {
                let all = crate::engine::leads(spots, self.led_by(spots, *step), *step);
                all.iter().flat_map(|path| run(path, 0.1524, color("Wires"))).collect()
            }
            Phase::Part { wires, labels, at, bends, slice, .. } => {
                let corners: Vec<XY> = bends.iter().copied().chain([self.cursor]).collect();
                let halves = parted(wires, *at, &corners, *slice);
                let mut out: Vec<Item> = halves.iter().flat_map(|p| &p.1).flat_map(|half| run(half, 1.5 * hair, 0xffe14dff)).collect();
                // The wire is still drawn whole under this, so its new ends are marked.
                out.extend(halves.iter().flat_map(|p| p.1.windows(2).flat_map(|w| [w[0][1], w[1][0]])).map(|end| item(0xffe14dff, Shape::Circle(end, 4. * hair, 1.5 * hair))));
                for (label, wire, was) in labels.iter().filter(|_| !*slice) {
                    let (place, parts) = &halves[*wire];
                    let to: Vec<XY> = parts[1..].iter().map(|p| p[0]).collect();
                    let by = sub(label_after(*was, wires[*wire], *place, &to), *was);
                    if by != [0.; 2] {
                        out.extend(items.iter().filter(|i| i.id == *label).map(|i| Item { id: 0, shape: shifted(&i.shape, by), color: (i.color & !0xff) | 0xb0, ..*i }));
                    }
                }
                out
            }
            Phase::Pairing { legs, drawn, vias, spans, .. } => {
                let last = legs.last().expect("a pair has a leg");
                let width = self.rules.pair_width;
                let mut out = Vec::new();
                for (leg, traces) in legs.iter().zip(drawn) {
                    out.extend(traces.iter().flat_map(|t| run(t, width, color(&leg.layer))));
                }
                match self.pair_lead.as_ref().filter(|l| !l.traces[0].is_empty()) {
                    Some(lead) => {
                        let shade = if lead.clear { (color(&last.layer) & !0xff) | 0xd0 } else { 0xffe14dff };
                        out.extend(lead.traces.iter().flat_map(|t| run(t, width, shade)));
                        out.extend(lead.pushed.iter().map(giving_way));
                    }
                    // Nothing fits: say where it would have to come from.
                    None => out.extend(run(&[pair::middle(last.from), self.cursor], hair, 0xffe14dff)),
                }
                for (both, span) in vias.iter().zip(spans) {
                    out.extend(both.iter().flat_map(|at| barrel(*at, span.as_ref())));
                }
                out
            }
            Phase::Routing { legs, vias, spans } => {
                let last = legs.last().expect("a route has a leg");
                let mut out = Vec::new();
                for leg in legs {
                    out.extend(run(&leg.points, self.rules.width, color(&leg.layer)));
                }
                let mut tail = vec![*last.points.last().expect("a leg has a start")];
                tail.extend(self.route_tail(legs));
                let blocked = self.lead.as_ref().is_some_and(|l| !l.clear);
                let shade = if blocked { 0xffe14dff } else { (color(&last.layer) & !0xff) | 0xd0 };
                out.extend(run(&tail, self.rules.width, shade));
                out.extend(self.lead.iter().flat_map(|l| &l.pushed).map(giving_way));
                for (&at, span) in vias.iter().zip(spans) {
                    out.extend(barrel(at, span.as_ref()));
                }
                out
            }
            Phase::Stepping { stack, steps, next, clear, .. } => {
                let mut out = Vec::new();
                let mut all = stack.hops.clone();
                all.push(*next);
                out.extend(run(&all[..stack.hops.len()], self.rules.width, HINT));
                out.extend(run(&all[stack.hops.len() - 1..], self.rules.width, if *clear { HINT } else { 0xffe14dff }));
                for (i, &at) in all.iter().enumerate().take(*steps) {
                    out.extend(dot(at, stack.size, stack.drill, if i < stack.hops.len() || *clear { 0xe3b72eff } else { 0xffe14dff }));
                }
                out
            }
            Phase::Path { points } => {
                let mut path = points.clone();
                let last = *path.last().expect("a path has a start");
                match &self.mode {
                    Mode::Wire { bus } => {
                        path.extend(elbow90(last, self.cursor, self.straight_first));
                        let (layer, width) = if *bus { ("Buses", 0.3) } else { ("Wires", 0.1524) };
                        run(&path, width, color(layer))
                    }
                    Mode::Sheet { .. } => boxed(normal(last, self.cursor), color("Sheets")),
                    Mode::Plate(Plate::Table, _) => {
                        let ([a, b], [across, down]) = table_between(last, self.cursor, self.text_height, self.grid);
                        let at = |i: usize, of: usize, k: usize| a[k] + (b[k] - a[k]) * i as f64 / of as f64;
                        let mut out: Vec<Item> = (0..=across).flat_map(|i| run(&[[at(i, across, 0), a[1]], [at(i, across, 0), b[1]]], hair, color(&self.layer))).collect();
                        out.extend((0..=down).flat_map(|i| run(&[[a[0], at(i, down, 1)], [b[0], at(i, down, 1)]], hair, color(&self.layer))));
                        out
                    }
                    Mode::Plate(..) => boxed(normal(last, self.cursor), color(&self.layer)),
                    Mode::Graphic(GraphicKind::Poly) if self.fill_polygon && self.layer == NOTES => {
                        if !same(last, self.cursor) && !same(path[0], self.cursor) {
                            path.push(self.cursor);
                        }
                        let ink = color(&self.layer);
                        if path.len() < 3 {
                            run(&path, self.graphic_width.max(hair), ink)
                        } else {
                            let fill = item((ink & !0xff) | 0x60, Shape::Polygon(path.clone().into(), 0.));
                            path.push(path[0]);
                            let mut out = run(&path, self.graphic_width.max(hair), ink);
                            out.insert(0, fill);
                            out
                        }
                    }
                    Mode::Graphic(GraphicKind::Rect) => boxed(normal(last, self.cursor), color(&self.layer)),
                    Mode::Graphic(GraphicKind::Circle) => {
                        let shape = Shape::Circle(last, dist(last, self.cursor), self.graphic_width.max(hair));
                        vec![item(color(&self.layer), shape)]
                    }
                    Mode::Graphic(GraphicKind::Ellipse | GraphicKind::EllipseArc) => {
                        let (to, shade, pen) = (self.cursor, color(&self.layer), self.graphic_width.max(hair));
                        let oval = Oval::between(path[0], *path.get(1).unwrap_or(&to));
                        match path[..] {
                            [_] => run(&oval.line(), pen, shade),
                            [_, _] => {
                                let mut out = run(&oval.line(), hair, HINT);
                                out.extend(run(&[oval.center, oval.at(oval.angle_to(to, 0.))], hair, HINT));
                                out
                            }
                            _ => {
                                let shown = part(oval, path[2], to);
                                let mut out = run(&shown.line(), pen, shade);
                                out.extend(shown.ends().iter().flatten().flat_map(|e| run(&[oval.center, *e], hair, HINT)));
                                out
                            }
                        }
                    }
                    Mode::Graphic(GraphicKind::Curve) => {
                        let (to, shade) = (self.cursor, color(&self.layer));
                        let (curve, handle) = match path[..] {
                            [start, first] => ([start, first, to, to], [start, first]),
                            [start, first, end] => ([start, first, across(end, to), end], [across(end, to), to]),
                            _ => return run(&[path[0], to], hair, HINT),
                        };
                        // The handles are shown apart.
                        let lines = Figure::Curve(curve).lines();
                        let mut out = run(&lines[0], self.graphic_width.max(hair), shade);
                        out.extend(run(&handle, hair, HINT));
                        out
                    }
                    Mode::Graphic(GraphicKind::Arc) => {
                        let bent = path.get(1).and_then(|&s| arc_through(path[0], s, self.cursor, self.straight_first));
                        let radius = run(&[path[0], *path.get(1).unwrap_or(&self.cursor)], hair, HINT);
                        match bent {
                            Some([a, m, b]) => {
                                // Close enough to read as round while it is being drawn.
                                let (r, from) = (dist(path[0], a), angle_of(path[0], a));
                                let half = turn(from, angle_of(path[0], m), true);
                                let sweep = if half < std::f64::consts::PI { 2. * half } else { 2. * (half - std::f64::consts::TAU) };
                                let mut arc: Vec<XY> = (0..=48)
                                    .map(|k| {
                                        let t = from + sweep * k as f64 / 48.;
                                        [path[0][0] + r * t.cos(), path[0][1] + r * t.sin()]
                                    })
                                    .collect();
                                arc.push(b);
                                let mut out = run(&arc, self.graphic_width.max(hair), color(&self.layer));
                                out.extend(radius);
                                out
                            }
                            None => radius,
                        }
                    }
                    Mode::Dimension(_) => {
                        let Some(d) = self.dimension(self.cursor) else { return vec![] };
                        let shapes = if d.flat() { vec![] } else { d.shapes() };
                        shapes.into_iter().chain(said(&d)).map(|s| item(color(&self.layer), s)).collect()
                    }
                    Mode::Measure => {
                        if path.len() == 1 {
                            path.push(self.cursor);
                        }
                        run(&path, hair, HINT)
                    }
                    _ => {
                        path.push(self.cursor);
                        run(&path, self.graphic_width.max(hair), color(&self.layer))
                    }
                }
            }
        }
    }
}

/// The part of an ellipse from towards `start` on to towards `end`.
pub(super) fn part(oval: Oval, start: XY, end: XY) -> Oval {
    let from = oval.angle_to(start, 0.);
    let to = oval.angle_to(end, from + 180.);
    Oval { part: Some([from, if to <= from { to + 360. } else { to }]), ..oval }
}
/// As far on the other side of `middle`.
pub(super) fn across(middle: XY, p: XY) -> XY {
    [0, 1].map(|i| ((2. * middle[i] - p[i]) * 1e6).round() / 1e6)
}
/// Its text while it changes.
fn said(d: &Dimension) -> Option<Shape> {
    let w = &d.words;
    (d.kind != Kind::Center && !d.flat()).then(|| Shape::Text(w.at, w.text.clone(), w.size[1], w.angle))
}

/// A shape turned about `pivot`, but with text that still reads to the right or upwards. `up`: it did the latter.
fn upright(shape: &Shape, pivot: XY, degrees: f64, up: bool) -> Shape {
    let turned = rotation::turned(shape, pivot, degrees);
    let reads = (degrees + if up { 90. } else { 0. }).rem_euclid(360.);
    if !shape.is_text() || reads < 179. {
        return turned;
    }
    let [x, y, r, b] = Item { id: 0, layer: 0, color: 0, shape: turned.clone() }.bounds();
    rotation::turned(&turned, [(x + r) / 2., (y + b) / 2.], 180.)
}
pub fn shifted(shape: &Shape, [dx, dy]: XY) -> Shape {
    let m = |p: &XY| [p[0] + dx, p[1] + dy];
    match shape {
        Shape::Line(a, b, w) => Shape::Line(m(a), m(b), *w),
        Shape::Circle(p, r, w) => Shape::Circle(m(p), *r, *w),
        Shape::Polygon(v, w) => Shape::Polygon(v.iter().map(m).collect(), *w),
        Shape::Text(p, s, h, a) => Shape::Text(m(p), s.clone(), *h, *a),
        Shape::Strokes(lines, w, h, s) => Shape::Strokes(lines.iter().map(|l| l.iter().map(m).collect()).collect(), *w, *h, s.clone()),
        Shape::Rect(p, s, a, r) => Shape::Rect(m(p), *s, *a, *r),
        Shape::Arc(p, r, a, s, w) => Shape::Arc(m(p), *r, *a, *s, *w),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item 1 at the origin, item 2 at (10, 0); wires and tracks connect at x = 20.
    struct Fake;
    #[test]
    fn a_selection_turns_by_steps_or_by_hand() {
        let mut t = Tools { grid: 1., ..Tools::default() };
        t.selection = [1].into();
        let by = |edits: Vec<Edit>| match &edits[..] {
            [Edit::Rotate { ids, center, degrees }] => Some((ids.clone(), *center, (degrees * 1e6).round() / 1e6)),
            [] => None,
            other => panic!("{other:?}"),
        };
        // From 30 degrees to 90, but on a sheet, where nothing says how it stands, by 90.
        assert_eq!(by(t.rotate(90., Some([0.; 2]), Some(30.), &mut Fake)), Some((vec![1], [0.; 2], 60.)));
        assert_eq!(by(t.rotate(-90., Some([0.; 2]), Some(30.), &mut Fake)), Some((vec![1], [0.; 2], -30.)));
        assert_eq!(by(t.rotate(90., Some([0.; 2]), None, &mut Fake)), Some((vec![1], [0.; 2], 90.)));
        // By hand: nothing is written until the click, and the click counts where it is.
        t.turn_freely([0.; 2], 30., Some([5., 0.]));
        assert!(t.turning().is_some() && t.busy());
        t.turning_mut().unwrap().point([5., -5.]);
        assert_eq!(t.turning().unwrap().readout(), "75");
        assert_eq!(by(t.rotate(90., None, None, &mut Fake)), None);
        assert_eq!(t.turning().unwrap().readout(), "90");
        assert_eq!(by(t.down([0., -5.], [0., -5.], 1, Mods::default(), &mut Fake)), Some((vec![1], [0.; 2], 90.)));
        assert!(t.turning().is_none() && t.up([0., -5.], &mut Fake).is_empty() && t.selection.contains(&1));
        // Escape leaves it as it was and still selected.
        t.turn_freely([0.; 2], 30., None);
        t.cancel();
        assert!(!t.busy() && t.selection.contains(&1));
        // No angle, no end.
        t.turn_freely([0.; 2], 30., None);
        t.turning_mut().unwrap().key("-", false, false, Some("-"));
        assert_eq!(by(t.end_turn()), None);
        assert!(t.turning().is_some());
    }
    /// Pads of the parts 1 and 2 at 0 and 10, and a track 3 at 20.
    #[test]
    fn pads_go_with_their_parts_and_are_not_deleted_at_once() {
        const PADS: [u64; 2] = [5 << 49, 5 << 49 | 1];
        #[derive(Default)]
        struct Board(String);
        impl Picker for Board {
            fn hit(&mut self, at: XY) -> Option<u64> {
                [(PADS[0], 0.), (PADS[1], 10.), (3, 20.)].into_iter().find(|p| (p.1 - at[0]).abs() < 1.).map(|p| p.0)
            }
            fn within(&mut self, _: Rect, _: bool) -> Vec<u64> { vec![] }
            fn connects(&mut self, _: XY) -> bool { false }
            fn as_chosen(&mut self, ids: Vec<u64>) -> Vec<u64> { ids }
            fn workable(&mut self, ids: Vec<u64>) -> Vec<u64> {
                ids.into_iter().map(|id| PADS.iter().position(|p| *p == id).map_or(id, |i| i as u64 + 1)).collect()
            }
            fn refuse(&mut self, why: &str) { self.0 = why.into(); }
        }
        let (mut t, mut doc) = (Tools::default(), Board::default());
        let click = |t: &mut Tools, doc: &mut Board, x: f64, shift: bool| {
            let mods = Mods { shift, ..Mods::default() };
            t.down([x, 0.], [x, 0.], 1, mods, doc);
            t.up([x, 0.], doc);
        };
        let drag = |t: &mut Tools, doc: &mut Board, x: f64| {
            t.down([x, 0.], [x, 0.], 1, Mods::default(), doc);
            t.moved([x + 5., 0.], 0.1);
            let edits = t.up([x + 5., 0.], doc);
            edits.iter().flat_map(|e| crate::editors::shared::touches(e).0).collect::<Vec<_>>()
        };
        click(&mut t, &mut doc, 0., false);
        click(&mut t, &mut doc, 20., true);
        assert_eq!((t.ids(), t.asked(&mut doc)), (vec![3, PADS[0]], vec![3, PADS[0]]));
        assert!(t.delete(&mut doc).is_empty() && doc.0 == PADS_WIDENED);
        assert_eq!(t.ids(), [1, 3]);
        assert!(matches!(&t.delete(&mut doc)[..], [Edit::Delete { ids }] if ids[..] == [1, 3]));
        // Over a pad with nothing chosen it is the part at once.
        t.point([0., 0.]);
        assert!(matches!(&t.delete(&mut doc)[..], [Edit::Delete { ids }] if ids[..] == [1]));
        // Dragged at one of them, both parts and the track go.
        click(&mut t, &mut doc, 0., false);
        click(&mut t, &mut doc, 10., true);
        click(&mut t, &mut doc, 20., true);
        assert_eq!(drag(&mut t, &mut doc, 10.), [1, 2, 3]);
        // At something else, only that.
        click(&mut t, &mut doc, 0., false);
        assert_eq!(drag(&mut t, &mut doc, 20.), [3]);
        assert_eq!(drag(&mut t, &mut doc, 0.), [1]);
    }
    #[test]
    fn wires_come_apart_and_labels_count_on() {
        let one = [[[0., 0.], [10., 0.]]];
        assert_eq!(parted(&one, [4., 1.], &[[4., 0.]], false), [([4., 0.], vec![[[0., 0.], [4., 0.]], [[4., 0.], [10., 0.]]])]);
        assert_eq!(parted(&one, [4., 0.], &[[5., 3.]], false)[0].1, [[[0., 0.], [5., 3.]], [[5., 3.], [10., 0.]]]);
        assert_eq!(parted(&one, [4., 0.], &[[2., 0.]], true)[0].1, [[[0., 0.], [2., 0.]], [[4., 0.], [10., 0.]]]);
        // Several come apart in the middle and move alike.
        let two = [one[0], [[0., 5.], [20., 5.]]];
        assert_eq!(parted(&two, [9., 9.], &[[5., 1.]], false)[1], ([10., 5.], vec![[[0., 5.], [10., 6.]], [[10., 6.], [20., 5.]]]));
        // A label keeps its place on its own part of the wire, and is held at the end of it or beside.
        let label = |x: f64, to: &[XY]| label_after([x, 0.], one[0], [4., 0.], to);
        assert_eq!([label(3., &[[6., 0.]]), label(3., &[[2., 0.]]), label(3., &[[4., 4.]])], [[3., 0.], [2., 0.], [1.5, 1.5]]);
        assert_eq!([label(6., &[[8., 0.]]), label(6., &[[8., 0.], [5., 0.]]), label(6., &[[5., 0.]])], [[8., 0.], [8., 0.], [6., 0.]]);
        // What KiCad 17.4 saved, in mil: one corner, two and three.
        let mil = |x: f64, to: &[XY]| {
            let of = |p: XY| p.map(|v| v * 0.0254);
            label_after(of([x, 4000.]), [of([2000., 4000.]), of([8000., 4000.])], of([5000., 4000.]), &to.iter().copied().map(of).collect::<Vec<_>>()).map(|v| (v / 0.00254).round() / 10.)
        };
        for (to, left, right) in [
            (&[[3500., 4000.]][..], [3500., 4000.], [6000., 4000.]),
            (&[[5000., 5000.]], [3800., 4600.], [6200., 4600.]),
            (&[[5000., 5000.], [7000., 4500.]], [3800., 4600.], [5941.2, 4764.7]),
            (&[[4700., 4650.], [5850., 4400.], [6850., 5000.]], [3890.4, 4455.1], [5654.9, 4442.4]),
        ] {
            assert_eq!([mil(4000., to), mil(6000., to)], [left, right], "{to:?}");
        }
        assert_eq!([label(0., &[[2., 2.]]), label(10., &[[2., 2.]])], [[0., 0.], [10., 0.]], "at the ends that stay");
        for (was, now) in [("D0", "D1"), ("BUS09_N", "BUS10_N"), ("A099", "A100"), ("9", "10"), ("CLK", "CLK"), ("µ7é", "µ8é")] {
            assert_eq!(counted_on(was), now);
        }
    }
    impl Picker for Fake {
        fn hit(&mut self, at: XY) -> Option<u64> {
            [(1, [0., 0.]), (2, [10., 0.])].into_iter().find(|(_, p)| dist(*p, at) < 1.).map(|(id, _)| id)
        }
        fn within(&mut self, [x, _, r, _]: Rect, touching: bool) -> Vec<u64> {
            let mut out = vec![];
            for (id, at) in [(1, 0.), (2, 10.)] {
                if (x <= at - 1. && r >= at + 1.) || (touching && x <= at + 1. && r >= at - 1.) {
                    out.push(id);
                }
            }
            out
        }
        fn connects(&mut self, at: XY) -> bool {
            at[0] == 20.
        }
    }
    fn click(t: &mut Tools, at: XY, clicks: usize, mods: Mods) -> Vec<Edit> {
        t.moved(at, 0.1);
        let mut out = t.down(at, at, clicks, mods, &mut Fake);
        out.extend(t.up(at, &mut Fake));
        out
    }
    const NONE: Mods = Mods { shift: false, ctrl: false };

    #[test]
    fn click_shift_ctrl_and_empty_space_select() {
        let mut t = Tools::default();
        click(&mut t, [0., 0.], 1, NONE);
        click(&mut t, [10., 0.], 1, Mods { shift: true, ctrl: false });
        assert_eq!(t.ids(), [1, 2]);
        click(&mut t, [0., 0.], 1, Mods { shift: false, ctrl: true });
        assert_eq!(t.ids(), [2]);
        click(&mut t, [50., 50.], 1, NONE);
        assert!(t.selection.is_empty());
    }

    #[test]
    fn a_block_without_room_waits_for_ctrl() {
        #[derive(Default)]
        struct Says(usize);
        impl Picker for Says {
            fn hit(&mut self, _: XY) -> Option<u64> { Some(1) }
            fn within(&mut self, _: Rect, _: bool) -> Vec<u64> { vec![] }
            fn connects(&mut self, _: XY) -> bool { false }
            fn refuse(&mut self, _: &str) { self.0 += 1 }
        }
        let mut says = Says::default();
        let mut t = Tools::default();
        t.point([0., 0.]);
        t.pick_up(true, false, &mut says);
        assert!(t.drags() && t.to_hold().is_some());
        t.take_hold(Some(Held::block_of(vec![1])));
        t.moved([5., 0.], 0.1);
        t.led(Dragged { aim: [5., 0.], to: [5., 0.], clear: false, ..Dragged::default() });
        assert!(t.down([5., 0.], [5., 0.], 1, NONE, &mut says).is_empty());
        assert!(says.0 == 1 && t.drags(), "it is still in hand");
        assert_eq!(t.down([5., 0.], [5., 0.], 1, Mods { shift: false, ctrl: true }, &mut says), [Edit::Drag { ids: vec![1], delta: [5., 0.] }]);
        assert!(!t.drags());
    }

    #[test]
    fn ellipses_fill_a_box_and_arcs_take_two_more_clicks() {
        let mut t = Tools { mode: Mode::Graphic(GraphicKind::Ellipse), ..Tools::default() };
        let put = |edits: Vec<Edit>| match edits.into_iter().next() {
            Some(Edit::Graphic { shape: Graphic::Ellipse(o), .. }) => Some(o),
            _ => None,
        };
        let whole = Oval { center: [5., 2.], long: 5., short: 2., turn: 0., part: None };
        assert!(click(&mut t, [0., 0.], 1, NONE).is_empty() && click(&mut t, [10., 0.], 1, NONE).is_empty());
        assert_eq!(put(click(&mut t, [10., 4.], 1, NONE)), Some(whole));
        t.set_mode(Mode::Graphic(GraphicKind::EllipseArc));
        for at in [[0., 0.], [10., 4.], [5., 9.]] {
            assert!(click(&mut t, at, 1, NONE).is_empty());
        }
        assert_eq!(put(click(&mut t, [20., 2.], 1, NONE)), Some(Oval { part: Some([90., 360.]), ..whole }));
    }

    #[test]
    fn polygon_fill_is_optional_and_scoped_to_sheets() {
        for (layer, fill, close) in [(NOTES, true, true), (NOTES, true, false), (NOTES, false, true), ("F.SilkS", true, false)] {
            let mut t = Tools { mode: Mode::Graphic(GraphicKind::Poly), layer: layer.into(), ..Tools::default() };
            assert!(!t.fill_polygon);
            t.fill_polygon = fill;
            let corners = [[0., 0.], [10., 0.], [5., 5.]];
            for at in corners {
                assert!(click(&mut t, at, 1, NONE).is_empty());
            }
            let preview = t.preview(&Scene::new(vec![]), 10., &|_| 0xffffffff);
            assert_eq!(preview.iter().any(|i| matches!(&i.shape, Shape::Polygon(_, 0.))), fill && layer == NOTES);
            let edits = if close { click(&mut t, corners[0], 1, NONE) } else { t.finish() };
            let [Edit::Graphic { shape, .. }] = edits.as_slice() else { panic!("expected a single graphic") };
            match shape {
                Graphic::FilledPoly(v) if fill && layer == NOTES => assert_eq!(v, &corners),
                Graphic::Poly(v) if !fill || layer != NOTES => assert_eq!(v, &corners),
                _ => panic!("unexpected polygon {shape:?}"),
            }
        }
    }

    #[test]
    fn curves_go_on_from_one_another() {
        let mut t = Tools { mode: Mode::Graphic(GraphicKind::Curve), graphic_width: 0.1, ..Tools::default() };
        let put = |edits: Vec<Edit>| match edits.into_iter().next() {
            Some(Edit::Graphic { shape: Graphic::Curve(v), .. }) => Some(v),
            _ => None,
        };
        for at in [[0., 0.], [1., 2.], [5., 0.]] {
            assert!(click(&mut t, at, 1, NONE).is_empty());
        }
        assert_eq!(put(click(&mut t, [6., -2.], 1, NONE)), Some([[0., 0.], [1., 2.], [4., 2.], [5., 0.]]));
        // Its end and the handle there begin the next.
        assert!(click(&mut t, [9., 0.], 1, NONE).is_empty());
        assert_eq!(put(click(&mut t, [9., 0.], 1, NONE)), Some([[5., 0.], [6., -2.], [9., 0.], [9., 0.]]));
    }

    #[test]
    fn a_selection_box_goes_by_the_mouse_and_not_by_the_grid() {
        let mut t = Tools::default();
        t.down([20.3, 20.4], [20., 20.], 1, Mods::default(), &mut Fake);
        t.moved_to([20.4, 20.4], [20., 20.], 0.2);
        assert!(!matches!(t.phase, Phase::Marquee { .. }));
        t.moved_to([20.7, 20.8], [20., 20.], 0.2);
        assert!(matches!(t.phase, Phase::Marquee { from, to, .. } if from == [20.3, 20.4] && to == [20.7, 20.8]), "{:?}", t.phase);
    }

    #[test]
    fn marquee_direction_decides_inside_or_touching() {
        for (from, to, want) in [([-2., -2.], [10., 2.], vec![1]), ([10., 2.], [-2., -2.], vec![1, 2])] {
            let mut t = Tools::default();
            // press off any item so it starts a marquee
            t.down(from, from, 1, NONE, &mut Fake);
            t.moved(to, 0.1);
            t.up(to, &mut Fake);
            assert_eq!(t.ids(), want);
        }
    }

    #[test]
    fn items_are_carried_one_after_another() {
        let (mut t, mut doc, none) = (Tools::default(), Fake, Mods::default());
        t.point([3., 3.]);
        let two = || vec![(1, [0., 0.], "R1".to_string()), (2, [10., 0.], "R2".to_string())];
        t.carry_each(two());
        assert_eq!((t.ids(), t.carried(), t.in_line()), (vec![1], Some([3., 3.]), Some(("R1", 1, 2))));
        assert_eq!(t.down([4., 0.], [4., 0.], 1, none, &mut doc), [Edit::Move { ids: vec![1], delta: [4., 0.] }]);
        // Where it is already it stays, and the next one is not left out.
        assert_eq!((t.ids(), t.carried()), (vec![2], Some([-6., 0.])));
        assert!(t.down([10., 0.], [10., 0.], 1, none, &mut doc).is_empty());
        assert!(!t.busy());
        // Esc leaves this one and the rest.
        t.carry_each(two());
        t.cancel();
        assert!(!t.busy() && t.down([4., 9.], [4., 9.], 1, none, &mut doc).is_empty() && t.carried().is_none());
        // A double click puts one down and stops there, whatever was taken up in between.
        t.carry_each(two());
        assert_eq!(t.down([4., 0.], [4., 0.], 1, none, &mut doc).len(), 1);
        assert!(t.down([4., 0.], [4., 0.], 2, none, &mut doc).is_empty() && !t.busy() && t.in_line().is_none());
        // Tab leaves the first where it was; after the last there is nothing to skip.
        t.carry_each(two());
        assert!(t.skip() && t.in_line() == Some(("R2", 2, 2)));
        assert!(t.skip() && !t.busy() && !t.skip());
        t.carry_each(two());
        assert!(t.finish().is_empty() && !t.busy() && t.in_line().is_none());
    }
    #[test]
    fn the_order_of_choosing_is_kept() {
        let mut t = Tools::default();
        for id in [7, 3, 5] {
            t.selection.insert(id);
            t.in_order();
        }
        assert_eq!(t.in_order(), [7, 3, 5]);
        t.selection.remove(&3);
        t.in_order();
        t.selection.extend([9, 3]);
        assert_eq!(t.in_order(), [7, 5, 3, 9]);
    }
    #[test]
    fn dragging_moves_and_a_click_does_not() {
        let mut t = Tools::default();
        t.down([0., 0.], [0., 0.], 1, NONE, &mut Fake);
        t.moved([0.05, 0.], 0.1);
        assert!(t.up([0.05, 0.], &mut Fake).is_empty());
        t.down([0., 0.], [0., 0.], 1, NONE, &mut Fake);
        t.moved([3., 4.], 0.1);
        assert_eq!(t.up([3., 4.], &mut Fake), [Edit::Move { ids: vec![1], delta: [3., 4.] }]);
    }

    #[test]
    fn m_picks_up_under_the_cursor_and_escape_puts_it_back() {
        let mut t = Tools::default();
        t.moved([0., 0.], 0.1);
        t.pick_up(true, false, &mut Fake);
        t.moved([5., 0.], 0.1);
        t.cancel();
        assert!(!t.busy());
        t.moved([0., 0.], 0.1);
        t.pick_up(true, false, &mut Fake);
        assert_eq!(click(&mut t, [5., 0.], 1, NONE), [Edit::Drag { ids: vec![1], delta: [5., 0.] }]);
    }

    #[test]
    fn m_before_the_mouse_has_come_carries_from_where_it_appears() {
        let mut t = Tools::default();
        t.selection.insert(1);
        t.pick_up(false, false, &mut Fake);
        t.moved([100., 50.], 0.1);
        t.moved([102., 50.], 0.1);
        let edits = t.down([102., 50.], [102., 50.], 1, Mods::default(), &mut Fake);
        assert_eq!(edits, vec![Edit::Move { ids: vec![1], delta: [2., 0.] }]);
    }
    #[test]
    fn wire_bends_once_and_ends_on_a_connection() {
        let mut t = Tools::default();
        t.set_mode(Mode::Wire { bus: false });
        assert!(click(&mut t, [0., 0.], 1, NONE).is_empty());
        let made = click(&mut t, [20., 5.], 1, NONE);
        assert_eq!(made, [Edit::Wire { points: vec![[0., 0.], [20., 0.], [20., 5.]], bus: false }]);
        assert_eq!(t.mode(), &Mode::Wire { bus: false });
    }

    /// An item at the origin with a free end at (0.5, 0).
    struct Open;
    impl Picker for Open {
        fn loose_end(&mut self, item: u64, _: XY, at: XY) -> Option<(XY, Starts)> {
            (item == 1 && at == [0.5, 0.]).then_some((at, Starts::Wire))
        }
        fn hit(&mut self, at: XY) -> Option<u64> {
            Fake.hit(at)
        }
        fn within(&mut self, area: Rect, touching: bool) -> Vec<u64> {
            Fake.within(area, touching)
        }
        fn connects(&mut self, at: XY) -> bool {
            Fake.connects(at)
        }
    }
    #[test]
    fn a_click_on_a_free_end_draws_one_wire() {
        let ready = || Tools { self_starting: true, ..Tools::default() };
        let click = |t: &mut Tools, at: XY, clicks: usize, mods: Mods| {
            t.moved(at, 0.1);
            let mut out = t.down(at, at, clicks, mods, &mut Open);
            out.extend(t.up(at, &mut Open));
            out
        };
        let free = [0.5, 0.];
        let mut t = ready();
        click(&mut t, free, 1, NONE);
        assert_eq!((t.mode(), t.selection.len()), (&Mode::Wire { bus: false }, 0));
        assert_eq!(click(&mut t, [20., 0.], 1, NONE), [Edit::Wire { points: vec![free, [20., 0.]], bus: false }]);
        assert_eq!(t.mode(), &Mode::Select, "the tool goes with the wire");
        // Given up, and clicked twice in the same place.
        click(&mut t, free, 1, NONE);
        t.cancel();
        assert_eq!((t.mode(), t.busy()), (&Mode::Select, false));
        click(&mut t, free, 1, NONE);
        assert!(click(&mut t, free, 2, NONE).is_empty() && t.mode() == &Mode::Select);
        // Beside the end, with a key held or switched off it selects; pulled, the item is dragged.
        for (at, mods, on) in [([0., 0.], NONE, true), (free, Mods { shift: true, ctrl: false }, true), (free, NONE, false)] {
            let mut t = Tools { self_starting: on, ..Tools::default() };
            click(&mut t, at, 1, mods);
            assert_eq!((t.mode(), t.selection.len()), (&Mode::Select, 1));
        }
        let mut t = ready();
        t.moved(free, 0.1);
        t.down(free, free, 1, NONE, &mut Open);
        t.moved([5., 0.], 0.1);
        assert!(matches!(t.up([5., 0.], &mut Open)[..], [Edit::Move { .. }]));
        // The tool taken by hand stays.
        t.set_mode(Mode::Wire { bus: false });
        click(&mut t, free, 1, NONE);
        click(&mut t, [20., 0.], 1, NONE);
        assert_eq!(t.mode(), &Mode::Wire { bus: false });
    }

    #[test]
    fn double_click_ends_a_wire_in_open_space() {
        let mut t = Tools::default();
        t.set_mode(Mode::Wire { bus: true });
        click(&mut t, [0., 0.], 1, NONE);
        click(&mut t, [8., 0.], 1, NONE);
        let made = click(&mut t, [8., 0.], 2, NONE);
        assert_eq!(made, [Edit::Wire { points: vec![[0., 0.], [8., 0.]], bus: true }]);
    }

    /// No track gets past x = 15.
    struct Walled;
    impl Picker for Walled {
        fn route_lead(&mut self, _: &Tools, _: XY, from: XY, to: XY, straight: bool) -> Lead {
            Lead { points: elbow45(from, to, straight), clear: to[0] < 15., ..Lead::default() }
        }
        fn hit(&mut self, _: XY) -> Option<u64> {
            None
        }
        fn within(&mut self, _: Rect, _: bool) -> Vec<u64> {
            vec![]
        }
        fn connects(&mut self, _: XY) -> bool {
            false
        }
    }

    #[test]
    fn a_refused_double_click_keeps_the_route() {
        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        for (at, clicks) in [([0., 0.], 1), ([10., 0.], 1), ([18., 0.], 1), ([18., 0.], 2)] {
            t.moved(at, 0.1);
            assert!(t.down(at, at, clicks, NONE, &mut Walled).is_empty());
        }
        assert!(t.busy());
        // Where the track may go, a double click still ends it.
        t.moved([12., 0.], 0.1);
        assert!(t.down([12., 0.], [12., 0.], 1, NONE, &mut Walled).is_empty());
        let made = t.down([12., 0.], [12., 0.], 2, NONE, &mut Walled);
        let [Edit::Route { legs, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!(legs[0].points, [[0., 0.], [12., 0.]]);
    }

    /// Pads of a pair at the origin and at x = 20. Nothing gets past x = 30.
    struct Paired;
    impl Picker for Paired {
        fn hit(&mut self, _: XY) -> Option<u64> {
            None
        }
        fn within(&mut self, _: Rect, _: bool) -> Vec<u64> {
            vec![]
        }
        fn connects(&mut self, _: XY) -> bool {
            false
        }
        fn pair_start(&mut self, _: XY, layer: &str) -> Option<PairStart> {
            let nets = ["D+".into(), "D-".into()];
            Some(PairStart { nets, at: [[0., 0.5], [0., -0.5]], layer: layer.into(), width: Some(0.2), gap: Some(0.1), ..Default::default() })
        }
        fn pair_lead(&mut self, t: &Tools, _: &Two<String>, leg: &PairLeg, _: XY, to: XY, vias: Option<&Span>) -> PairLead {
            let mut corners = if leg.corners.is_empty() { vec![[leg.from[0][0] + 0.6, leg.from[0][1] - 0.5]] } else { vec![] };
            corners.push(to);
            let end = (vias.is_some() || to[0] == 20.).then_some([[to[0] + 0.6, to[1] + 0.5], [to[0] + 0.6, to[1] - 0.5]]);
            let line: Vec<XY> = leg.corners.iter().chain(&corners).copied().collect();
            let traces = pair::traces(leg.from, &line, end, t.pair_sizes().pitch()).unwrap_or_default();
            PairLead { corners: line, traces, clear: to[0] < 30., end, ..Default::default() }
        }
    }

    #[test]
    fn layer_toggle_checks_each_guided_via_before_changing_either_leg() {
        #[derive(Default)]
        struct Flex(Vec<XY>, String);
        impl Picker for Flex {
            fn hit(&mut self, _: XY) -> Option<u64> { None }
            fn within(&mut self, _: Rect, _: bool) -> Vec<u64> { vec![] }
            fn connects(&mut self, _: XY) -> bool { false }
            fn pair_lead(&mut self, t: &Tools, nets: &Two<String>, leg: &PairLeg, raw: XY, to: XY, vias: Option<&Span>) -> PairLead {
                Paired.pair_lead(t, nets, leg, raw, to, vias)
            }
            fn check_layer_change(&mut self, _: &Tools, next: &str, toggle: bool, _: Option<&Span>, at: XY) -> Result<String, String> {
                if !toggle {
                    assert_eq!(next, "In1.Cu");
                    return Ok(next.into());
                }
                self.0.push(at);
                if at[1] <= 0. { Err("outside stack".into()) } else { Ok(next.into()) }
            }
            fn refuse(&mut self, why: &str) { self.1 = why.into(); }
        }
        let mut t = Tools::default();
        t.set_mode(Mode::Pair);
        t.moved([0., 0.5], 0.1);
        t.down([0., 0.5], [0., 0.5], 1, NONE, &mut Paired);
        t.moved([10., 0.], 0.1);
        let mut flex = Flex::default();
        t.via([10.1, 0.1], &mut flex);
        assert_eq!(flex.0, [[10.6, 0.5], [10.6, -0.5]]);
        assert_eq!(flex.1, "outside stack");
        assert_eq!(t.leg_layer(), "F.Cu");
        assert!(matches!(&t.phase, Phase::Pairing { legs, vias, .. } if legs.len() == 1 && vias.is_empty()));

        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        click(&mut t, [0., 0.], 1, NONE);
        t.way = Way::Free;
        t.moved([10., 0.], 0.1);
        t.via([10.1, 0.1], &mut flex);
        assert_eq!(flex.0.last(), Some(&[10., 0.]));
        assert!(matches!(&t.phase, Phase::Routing { legs, vias, .. } if legs.len() == 1 && vias.is_empty()));
        t.go_to("In1.Cu".into(), [10., 0.], &mut flex);
        assert_eq!(t.leg_layer(), "In1.Cu");
        assert_eq!(flex.0.len(), 3);
    }

    #[test]
    fn a_pair_goes_on_through_vias_of_any_kind() {
        let mut t = Tools::default();
        t.set_mode(Mode::Pair);
        t.moved([0., 0.5], 0.1);
        t.down([0., 0.5], [0., 0.5], 1, NONE, &mut Paired);
        let micro = Span { ends: ["F.Cu".into(), "In1.Cu".into()], micro: true, size: 0.3, drill: 0.1, stack: None };
        let mut onto = |t: &mut Tools, x: f64, next: &str, span: Option<Span>| {
            t.moved([x, 0.], 0.1);
            t.go_through(next.into(), span, [x, 0.], &mut Paired);
            assert_eq!(t.leg_layer(), next);
        };
        onto(&mut t, 5., "In1.Cu", Some(micro.clone()));
        onto(&mut t, 10., "B.Cu", None);
        // Taken back, the kinds stay with their vias.
        t.step_back();
        t.step_back();
        assert_eq!(t.leg_layer(), "F.Cu");
        onto(&mut t, 5., "B.Cu", None);
        t.step_back();
        onto(&mut t, 5., "In1.Cu", Some(micro.clone()));
        onto(&mut t, 10., "B.Cu", None);
        t.moved([20., 0.], 0.1);
        let made = t.down([20., 0.], [20., 0.], 1, NONE, &mut Paired);
        let [Edit::RoutePair { halves, .. }] = &made[..] else { panic!("{made:?}") };
        for half in halves {
            assert_eq!((half.vias.len(), &half.spans[..]), (2, &[Some(micro.clone()), None][..]));
            assert_eq!(half.legs.iter().map(|l| l.layer.as_str()).collect::<Vec<_>>(), ["F.Cu", "In1.Cu", "B.Cu"]);
        }
    }

    #[test]
    fn a_pair_is_one_edit_with_both_halves_and_their_vias() {
        let mut t = Tools::default();
        t.set_mode(Mode::Pair);
        let at = |t: &mut Tools, at: XY, clicks| {
            t.moved(at, 0.1);
            t.down(at, at, clicks, NONE, &mut Paired)
        };
        for p in [[0., 0.5], [5., 0.], [35., 0.]] {
            assert!(at(&mut t, p, 1).is_empty());
        }
        assert!(at(&mut t, [35., 0.], 2).is_empty(), "refused, and the pair so far stays");
        t.moved([10., 0.], 0.1);
        t.via([10., 0.], &mut Paired);
        assert_eq!((t.layer.as_str(), t.routing()), ("B.Cu", true));
        t.step_back();
        assert_eq!(t.layer, "F.Cu");
        t.via([10., 0.], &mut Paired);
        let (nets, [p, n]) = t.paired().unwrap();
        assert_eq!(nets, &["D+", "D-"]);
        assert!((p - n).abs() < 1e-9 && p > 10.);
        t.keep_loops = true;
        let made = at(&mut t, [20., 0.], 1);
        let [Edit::RoutePair { halves, width, keep_loops: true, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!((*width, t.busy()), (0.2, false));
        for (half, y) in halves.iter().zip([0.5, -0.5]) {
            assert_eq!(half.vias, [[10.6, y]]);
            assert_eq!(half.legs.iter().map(|l| l.layer.as_str()).collect::<Vec<_>>(), ["F.Cu", "B.Cu"]);
            assert_eq!((half.legs[0].points[0], *half.legs[1].points.last().unwrap()), ([0., y], [20.6, y]));
        }
        // Stopped in the open, it goes to the last corner.
        assert!(at(&mut t, [0., 0.5], 1).is_empty() && at(&mut t, [5., 0.], 1).is_empty());
        t.moved([9., 0.], 0.1);
        let made = t.finish();
        let [Edit::RoutePair { halves, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!(halves[0].legs[0].points.last().unwrap()[0], 5.);
    }

    #[test]
    fn a_route_goes_through_a_via_between_some_layers() {
        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        click(&mut t, [0., 0.], 1, NONE);
        t.moved([10., 4.], 0.1);
        let span = Span { ends: ["F.Cu".into(), "In1.Cu".into()], micro: true, size: 0.3, drill: 0.1, stack: None };
        t.go_through("In1.Cu".into(), Some(span.clone()), [10., 4.], &mut Fake);
        assert_eq!(t.leg_layer(), "In1.Cu");
        t.moved([10., 9.], 0.1);
        t.go_to("B.Cu".into(), [10., 9.], &mut Fake);
        // Backspace takes the last via away with what it is.
        t.step_back();
        t.moved([20., 4.], 0.1);
        let made = click(&mut t, [20., 4.], 1, NONE);
        let [Edit::Route { vias, spans, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!((vias.len(), &spans[..]), (1, &[Some(span)][..]));
    }
    /// Every stack has three vias, and room but at x = 13.
    struct Steps;
    impl Picker for Steps {
        fn hit(&mut self, _: XY) -> Option<u64> { None }
        fn within(&mut self, _: Rect, _: bool) -> Vec<u64> { vec![] }
        fn connects(&mut self, _: XY) -> bool { false }
        fn stack_footing(&mut self, _: &Stack, _: XY, at: XY) -> Option<Footing> {
            Some(Footing { at, net: "A".into(), steps: 3, micro: Some((0.3, 0.1)) })
        }
        fn stack_fits(&mut self, _: &str, stack: &Stack, _: usize) -> bool {
            stack.hops.iter().all(|h| h[0] != 13.)
        }
    }
    #[test]
    fn stacks_are_stepped_down_and_a_track_goes_on_from_them() {
        let aside = Stack { ends: ["F.Cu".into(), "In3.Cu".into()], staggered: true, by_class: true, pitch: 1., preset: "Aside".into(), ..Stack::default() };
        let mut t = Tools::default();
        t.set_mode(Mode::Stack(Box::new(aside.clone())));
        let go = |t: &mut Tools, at: XY, mods| { t.moved(at, 0.1); t.guide(at, &mut Steps); t.down(at, at, 1, mods, &mut Steps) };
        assert!(go(&mut t, [10., 5.], NONE).is_empty() && go(&mut t, [15., 5.2], NONE).is_empty());
        assert_eq!(t.stepping(), Some((2, 3)));
        t.step_back();
        assert!(go(&mut t, [10., 1.], NONE).is_empty());
        let made = go(&mut t, [13., 0.], Mods { ctrl: true, ..NONE });
        let [Edit::Stack { stack, net, was: None, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!((net.as_str(), stack.size, &stack.hops[..]), ("A", 0.3, &[[10., 5.], [10., 4.], [10.6, 3.2]][..]));
        // The tool stays in hand for the next.
        assert!(matches!(t.mode(), Mode::Stack(_)) && !t.busy());

        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        t.down([0., 0.], [0., 0.], 1, NONE, &mut Steps);
        t.net = "A".into();
        t.moved([10., 0.], 0.1);
        assert!(t.stack_through(Stack { ends: ["In1.Cu".into(), "In2.Cu".into()], ..aside.clone() }, [10., 0.], &mut Steps).is_empty() && t.routing());
        let made = t.stack_through(aside.clone(), [10., 0.], &mut Steps);
        assert!(matches!(&made[..], [Edit::Route { legs, .. }] if legs.len() == 1 && legs[0].points == [[0., 0.], [10., 0.]]));
        assert!(go(&mut t, [12., 0.], NONE).is_empty());
        let made = go(&mut t, [11., 3.], NONE);
        assert!(matches!(&made[..], [Edit::Stack { stack, .. }] if stack.hops == [[10., 0.], [11., 0.], [11., 1.]]));
        assert_eq!((t.leg_layer(), t.routing(), t.net.as_str()), ("In3.Cu", true, "A"));
        t.moved([11., 9.], 0.1);
        assert!(t.stack_through(aside, [11., 9.], &mut Steps).len() == 1, "and back up through one");
        t.cancel();
        assert!(*t.mode() == Mode::Route && !t.busy());
    }
    #[test]
    fn route_changes_layer_at_a_via() {
        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        click(&mut t, [0., 0.], 1, NONE);
        t.moved([10., 4.], 0.1);
        t.via([0.; 2], &mut Fake);
        assert_eq!(t.layer, "B.Cu");
        let made = click(&mut t, [20., 4.], 1, NONE);
        let [Edit::Route { legs, vias, .. }] = &made[..] else { panic!("{made:?}") };
        assert_eq!(vias, &[[10., 4.]]);
        assert_eq!(legs[0], Leg { layer: "F.Cu".into(), points: vec![[0., 0.], [6., 0.], [10., 4.]] });
        assert_eq!(legs[1], Leg { layer: "B.Cu".into(), points: vec![[10., 4.], [20., 4.]] });
    }

    #[test]
    fn stepping_back_past_a_via_returns_to_its_layer() {
        let mut t = Tools::default();
        t.set_mode(Mode::Route);
        click(&mut t, [0., 0.], 1, NONE);
        t.moved([10., 0.], 0.1);
        t.via([0.; 2], &mut Fake);
        t.step_back();
        assert_eq!(t.layer, "F.Cu");
        assert!(t.busy());
        t.step_back();
        t.step_back();
        assert!(!t.busy());
    }

    #[test]
    fn zone_needs_three_corners_and_closes_on_its_start() {
        let mut t = Tools::default();
        t.set_mode(Mode::Zone);
        for p in [[0., 0.], [5., 0.], [5., 5.]] {
            assert!(click(&mut t, p, 1, NONE).is_empty());
        }
        let made = click(&mut t, [0., 0.], 1, NONE);
        assert_eq!(made, [Edit::Zone { layer: "F.Cu".into(), points: vec![[0., 0.], [5., 0.], [5., 5.]], spec: ZoneSpec::default() }]);
        // On silkscreen the ticks for copper are left out.
        t.set_mode(Mode::Zone);
        t.layer = "F.SilkS".into();
        t.zone.layers = vec!["B.Cu".into(), "B.SilkS".into()];
        t.phase = Phase::Path { points: vec![[0., 0.], [5., 0.], [5., 5.]] };
        let spec = ZoneSpec { layers: vec!["B.SilkS".into()], ..ZoneSpec::default() };
        assert_eq!(t.finish(), [Edit::Zone { layer: "F.SilkS".into(), points: vec![[0., 0.], [5., 0.], [5., 5.]], spec }]);
        click(&mut t, [0., 0.], 1, NONE);
        assert!(t.finish().is_empty());
    }

    #[test]
    fn a_selected_outline_is_changed_by_its_corners() {
        let mut t = Tools::default();
        let drawn = |v: &[XY]| Drawn { figure: Figure::Poly(vec![v.to_vec()]), layer: "F.Cu".into(), width: 0. };
        let points = [[0., 0.], [10., 0.], [10., 10.], [0., 10.]];
        t.set_figure(Some((1, drawn(&points))));
        // Not selected, so a press is for the item under it.
        t.down([10., 10.], [10., 10.], 1, NONE, &mut Fake);
        assert!(!matches!(t.phase, Phase::Shape { .. }));
        t.cancel();
        t.selection = [1].into();
        t.down([10., 10.], [10., 10.], 1, NONE, &mut Fake);
        // A click alone changes nothing and keeps the selection.
        assert!(t.up([10., 10.], &mut Fake).is_empty() && t.ids() == [1]);
        t.down([10., 10.], [10., 10.], 1, NONE, &mut Fake);
        t.moved([12., 11.], 0.1);
        assert!(!t.preview(&Scene::default(), 10., &|_| 0xff).is_empty());
        let mut want = points;
        want[2] = [12., 11.];
        let made = |v: &[XY]| vec![Edit::Redraw { id: 1, figure: drawn(v).figure, also: None }];
        assert_eq!(t.up([12., 11.], &mut Fake), made(&want));
        // Escape in the middle leaves it as it was.
        t.down([10., 10.], [10., 10.], 1, NONE, &mut Fake);
        t.moved([15., 15.], 0.1);
        t.cancel();
        assert!(t.up([15., 15.], &mut Fake).is_empty());
        // The cursor is over no corner: the one last held goes.
        assert_eq!(t.remove_corner(0.5), Ok(made(&[points[0], points[1], points[3]])));
        t.moved([5., -1.], 0.1);
        assert_eq!(t.add_corner(), Ok(made(&[points[0], [5., 0.], points[1], points[2], points[3]])));
        t.selection.insert(2);
        assert!(t.add_corner().is_err());
    }

    #[test]
    fn a_selected_equal_table_exposes_distinct_column_and_row_grips_in_tools() {
        let mut t = Tools::default();
        let tb = crate::editors::corners::TableBox {
            origin: [10., 20.],
            angle: 0.,
            widths: vec![5., 5.],
            heights: vec![5., 5.],
        };
        t.set_figure(Some((7, Drawn { figure: Figure::Table(Box::new(tb)), layer: "F.SilkS".into(), width: 0.1 })));
        t.selection = [7].into();
        let grips = t.grips(0.5);
        assert_eq!(grips.len(), 4);
        assert_eq!(t.grip_at([15., 20.], 0.5), Some(Grip::Point(0)));
        assert_eq!(t.grip_at([10., 25.], 0.5), Some(Grip::Point(2)));
        t.down([15., 20.], [15., 20.], 1, NONE, &mut Fake);
        t.moved([18., 20.], 0.1);
        let edits = t.up([18., 20.], &mut Fake);
        assert_eq!(edits.len(), 1);
        let Edit::Redraw { id: 7, figure: Figure::Table(updated), also: None } = &edits[0] else { panic!() };
        assert_eq!(updated.widths, vec![8., 5.]);
        assert_eq!(updated.heights, vec![5., 5.]);
    }

    #[test]
    fn a_wire_goes_on_bending_until_a_double_click() {
        let part = |slice| {
            let mut t = Tools::default();
            t.part(vec![1], vec![[[0., 0.], [20., 0.]]], vec![], [5., 0.], slice);
            t
        };
        let made = |more: &[XY]| vec![Edit::BreakWires { ids: vec![1], at: [5., 0.], to: [5., 3.], more: more.to_vec(), slice: false }];
        let mut t = part(false);
        assert!(!t.bending() && click(&mut t, [5., 3.], 1, NONE).is_empty() && t.bending());
        assert!(click(&mut t, [9., 3.], 1, NONE).is_empty());
        // The second click of the two is where the first was.
        assert_eq!(click(&mut t, [9., 3.], 2, NONE), made(&[[9., 3.]]));
        assert!(!t.busy());
        // What Esc does then: the corners stay, the one at the cursor does not.
        let mut t = part(false);
        click(&mut t, [5., 3.], 1, NONE);
        t.point([12., 7.]);
        assert_eq!(t.finish(), made(&[]));
        assert!(part(false).finish().is_empty());
        assert_eq!(click(&mut part(true), [5., 3.], 1, NONE).len(), 1, "a loose end is put down once");
    }
    #[test]
    fn escape_unwinds_operation_then_tool_then_selection() {
        let mut t = Tools::default();
        click(&mut t, [0., 0.], 1, NONE);
        t.set_mode(Mode::Route);
        click(&mut t, [0., 0.], 1, NONE);
        t.cancel();
        assert_eq!((t.busy(), t.mode()), (false, &Mode::Route));
        t.cancel();
        assert_eq!((t.mode(), t.selection.len()), (&Mode::Select, 1));
        t.cancel();
        assert!(t.selection.is_empty());
    }
    #[test]
    fn a_chosen_text_is_tied_to_its_footprint() {
        use crate::canvas::Tether;
        let text = 1 << 51;
        let item = |id, layer, x| Item { id, layer, color: 0xff, shape: Shape::Circle([x, 0.], 1., 0.) };
        // A part with two texts and a pad, and another with one text.
        let mut scene = Scene::new(vec![item(1, 0, 0.), item(1, 5, 4.), item(1, 6, 8.), item(2, 5, 30.)]);
        scene.pieces = [(1, text), (2, text + 1), (3, text + 2)].into();
        scene.tethers = [(1, [4., 0.], [0., 0.]), (2, [8., 0.], [0., 0.]), (3, [30., 0.], [30., 0.])].map(|(shape, text, home)| Tether { shape, text, home }).into();
        let lines = |t: &Tools, scene: &Scene| -> Vec<[XY; 2]> {
            t.tethers(scene, 10.).iter().map(|i| match i.shape { Shape::Line(a, b, _) => [a, b], _ => panic!("{i:?}") }).collect()
        };
        let mut t = Tools::default();
        assert!(lines(&t, &scene).is_empty());
        t.selection = [text].into();
        assert_eq!(lines(&t, &scene), [[[4., 0.], [0., 0.]]]);
        // Only the text goes when it is carried by itself, both do with the footprint.
        let carry = || Phase::Carry { from: [1., 1.], to: [3., 6.], drag: false, copy: false, picked: false };
        t.phase = carry();
        assert_eq!(lines(&t, &scene), [[[6., 5.], [0., 0.]]]);
        t.selection = [1].into();
        assert_eq!(lines(&t, &scene), [[[6., 5.], [2., 5.]], [[10., 5.], [2., 5.]]]);
        t.phase = Phase::Idle;
        scene.hidden.insert(6);
        assert_eq!(lines(&t, &scene), [[[4., 0.], [0., 0.]]]);
        // One that stands where its footprint does has nothing to show.
        t.selection = [2].into();
        assert!(lines(&t, &scene).is_empty());
    }
    #[test]
    fn tables_are_cut_as_in_kicad() {
        // The same clicks in KiCad 10.99, with text of 1.5 mm and a grid of 0.5 mm.
        let (ends, cells) = table_between([49.52, 37.28], [157.02, 102.78], 1.5, 0.5);
        assert_eq!(cells, [4, 14]);
        assert!(same(ends[0], [49.52, 37.28]) && same(ends[1], [157.52, 100.28]));
        // Never smaller than one cell of five letters by three lines.
        assert_eq!(table_between([0., 0.], [1., 1.], 1., 0.25), ([[0., 0.], [5., 3.]], [1, 1]));
    }
    #[test]
    fn sizes_follow_the_layer_until_chosen() {
        let mut t = Tools::default();
        t.follow_layer();
        assert_eq!((t.graphic_width, t.text_height, t.pen()), (0.2, 1.5, 0.3));
        t.text_height = 3.;
        t.follow_layer();
        assert_eq!((t.text_height, t.pen()), (3., 0.6));
        t.layer = "F.SilkS".into();
        t.follow_layer();
        assert_eq!((t.graphic_width, t.text_height, t.pen()), (0.1, 1., 0.1));
    }

    /// `R` and `F` on the way belong to putting it down.
    #[test]
    fn what_is_carried_turns_and_flips_in_the_hand() {
        let none = Mods::default();
        let up = |t: &mut Tools, copy| {
            t.point([10., 10.]);
            t.selection = [1].into();
            t.pick_up(false, copy, &mut Fake);
            t.moved([13., 14.], 0.1);
        };
        let mut t = Tools::default();
        up(&mut t, false);
        // One item is held by its own place, and goes to the next multiple.
        assert!(t.rotate(90., Some([8., 10.]), Some(30.), &mut Fake).is_empty());
        let near = |a: XY, b: XY| assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9, "{a:?} is not {b:?}");
        near(t.lands([8., 10.]), [11., 14.]);
        near(t.lands([8. + 30f64.to_radians().cos(), 10. - 30f64.to_radians().sin()]), [11., 13.]);
        assert!(t.flip(Some([8., 10.]), Mirror::Horizontal, &mut Fake).is_empty());
        let shown = t.preview(&Scene::new(vec![Item { id: 1, layer: 0, color: 0xff0000ff, shape: Shape::Circle([8., 10.], 1., 0.) }]), 10., &|_| 0);
        assert!(shown.iter().any(|i| matches!(i.shape, Shape::Circle(p, ..) if (p[0] - 11.).hypot(p[1] - 14.) < 1e-9)));
        let done = t.down([13., 14.], [13., 14.], 1, none, &mut Fake);
        let [Edit::Move { delta, .. }, Edit::Flip { center, mirror: Mirror::Horizontal, .. }, Edit::Rotate { ids, center: c, degrees }] = &done[..] else { panic!("{done:?}") };
        assert_eq!((*delta, *center, *c, ids.as_slice()), ([3., 4.], [11., 14.], [11., 14.], &[1][..]));
        assert!((degrees + 60.).abs() < 1e-9, "turned by 60 and then over: {degrees}");
        // Given up, nothing of it stays.
        up(&mut t, false);
        t.rotate(90., Some([8., 10.]), None, &mut Fake);
        t.cancel();
        up(&mut t, true);
        near(t.lands([1., 2.]), [1., 2.]);
        t.flip(Some([8., 10.]), Mirror::Vertical, &mut Fake);
        let done = t.down([13., 14.], [13., 14.], 1, none, &mut Fake);
        assert!(matches!(&done[..], [Edit::Duplicate { .. }, Edit::Flip { mirror: Mirror::Vertical, .. }]), "{done:?}");
        // Several change places in the hand, first chosen first, before they are turned.
        up(&mut t, false);
        t.selection = [1, 2].into();
        t.chosen_in = vec![2, 1];
        assert!(t.swap_in_hand(&mut Fake));
        t.rotate(90., None, None, &mut Fake);
        let done = t.down([13., 14.], [13., 14.], 1, none, &mut Fake);
        assert!(matches!(&done[..], [Edit::Move { .. }, Edit::SwapPlaces { ids }, Edit::Rotate { .. }] if ids[..] == [2, 1]), "{done:?}");
        assert!(!t.swap_in_hand(&mut Fake), "nothing is in the hand");
        // With their wires too.
        t.keeps_wires = true;
        t.pick_up(true, false, &mut Fake);
        t.moved([15., 14.], 0.1);
        assert!(t.swap_in_hand(&mut Fake));
        let done = t.down([15., 14.], [15., 14.], 1, none, &mut Fake);
        assert!(matches!(&done[..], [Edit::Drag { .. }, Edit::SwapPlaces { ids }] if ids[..] == [2, 1]), "{done:?}");
        // The wires are told how it turned, also where it is put down at its old place.
        for to in [[15., 14.], [10., 10.]] {
            t.point([10., 10.]);
            t.selection = [1].into();
            t.pick_up(true, false, &mut Fake);
            t.moved(to, 0.1);
            assert!(t.rotate(90., Some([8., 10.]), None, &mut Fake).is_empty());
            let done = t.down(to, to, 1, none, &mut Fake);
            let [Edit::DragTurned { delta, about: [8., 10.], over: false, turn: 90., .. }, Edit::Rotate { center, degrees: 90., .. }] = &done[..] else { panic!("{done:?}") };
            assert_eq!((*delta, *center), ([to[0] - 10., to[1] - 10.], [to[0] - 2., to[1]]));
        }
        t.keeps_wires = false;
        up(&mut t, false);
        assert!(t.swap_in_hand(&mut Fake));
        t.swap_back();
        assert!(t.down([10., 10.], [10., 10.], 1, none, &mut Fake).is_empty());
        // Several are held by the cursor.
        up(&mut t, false);
        t.selection = [1, 2].into();
        t.rotate(90., Some([8., 10.]), None, &mut Fake);
        let done = t.down([10., 10.], [10., 10.], 1, none, &mut Fake);
        assert!(matches!(&done[..], [Edit::Rotate { center: [10., 10.], degrees: 90., .. }]), "{done:?}");
        // A new part is turned over before it is put down, and the next one too. Another tool forgets it.
        t.set_mode(Mode::PlaceFootprint("L:P".into()));
        t.rotate(90., None, None, &mut Fake);
        t.flip(None, Mirror::Horizontal, &mut Fake);
        for _ in 0..2 {
            let done = t.down([5., 5.], [5., 5.], 1, none, &mut Fake);
            assert!(matches!(&done[..], [Edit::PlaceFootprint { angle: 0., .. }, Edit::Flip { center: [5., 5.], mirror: Mirror::Horizontal, .. }, Edit::Rotate { center: [5., 5.], degrees: -90., .. }]), "{done:?}");
        }
        t.rotate(90., None, None, &mut Fake);
        assert!(matches!(&t.down([5., 5.], [5., 5.], 1, none, &mut Fake)[..], [Edit::PlaceFootprint { .. }, Edit::Flip { .. }]));
        t.flip(None, Mirror::Horizontal, &mut Fake);
        assert!(matches!(&t.down([5., 5.], [5., 5.], 1, none, &mut Fake)[..], [Edit::PlaceFootprint { angle: 0., .. }]));
        t.flip(None, Mirror::Vertical, &mut Fake);
        t.set_mode(Mode::Select);
        t.set_mode(Mode::PlaceFootprint("L:P".into()));
        assert!(matches!(t.down([5., 5.], [5., 5.], 1, none, &mut Fake)[..], [Edit::PlaceFootprint { angle: 0., .. }]));
        // The next unit takes how it lies from the edit itself, and can be turned on its own.
        t.set_mode(Mode::PlaceSymbol("L:S".into()));
        t.rotate(90., None, None, &mut Fake);
        t.flip(None, Mirror::Horizontal, &mut Fake);
        t.set_mode(Mode::PlaceUnit { like: 1, unit: 2, then: None });
        assert!(matches!(t.placed([5., 5.])[..], [Edit::PlaceUnit { angle: 90., over: true, .. }]), "{:?}", t.placed([5., 5.]));
        t.flip(None, Mirror::Horizontal, &mut Fake);
        assert!(matches!(t.placed([5., 5.])[..], [Edit::PlaceUnit { angle: 90., over: false, .. }]));
        // A paste stands as what is on the clipboard does.
        t.hold(r#"(kicad_pcb (footprint "a" (at 1 1 30)))"#.into(), vec![], [1., 1.]);
        t.rotate(90., None, None, &mut Fake);
        let done = t.down([5., 5.], [5., 5.], 1, none, &mut Fake);
        assert!(matches!(&done[..], [Edit::Paste { .. }, Edit::Rotate { center: [5., 5.], degrees, .. }] if (degrees - 60.).abs() < 1e-9), "{done:?}");
    }
}
