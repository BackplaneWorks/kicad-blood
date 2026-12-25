//! The strip above the canvas with the settings of the tool in hand: shapes and line widths, what
//! a zone joins and how, what a rule area keeps out, track and via sizes.
use crate::editors::tools::{GraphicKind, Keepout, Mode, NOTES, Plate, Tools, Way};
use crate::engine::{LayerInfo, dimensions::Kind, length};
use crate::theme::{Theme, layer_color};
use crate::ui::{Icon, icon, icon_button, tooltip};
use gpui::{prelude::*, *};
use std::rc::Rc;

/// One setting. The first group is typed or picked from a list, the second is switched by a click.
#[derive(Clone, Debug, PartialEq)]
pub enum Opt {
    Layer,
    Width,
    Text,
    Height,
    TrackWidth,
    Target,
    BumpSpacing,
    BumpHeight,
    PairWidth,
    PairGap,
    ViaSize,
    ViaDrill,
    Net,
    Name,
    Priority,
    Clearance,
    MinWidth,
    ThermalGap,
    Spoke,

    Shape(GraphicKind),
    /// A text by itself, or what else holds one.
    Written(Option<Plate>),
    Measures(Kind),
    Around(Way),
    PairsStay,
    RemoveLoops,
    /// A zone covers this layer too.
    Also(String),
    /// One more layer without copper, from a list.
    Another,
    Solid,
    FillPolygon,
    /// Sizes come from the net's class.
    ClassSizes,
    /// As long as the other half of the pair.
    Partner,
    /// Both halves of the pair at once.
    Both,
    /// Copper zone or rule area.
    RuleArea(bool),
    NoTracks,
    NoVias,
    NoPads,
    NoCopper,
    NoFootprints,
}
use Opt::*;

const SHAPES: [(GraphicKind, Icon, &str); 8] = [
    (GraphicKind::Line, Icon::Line, "Line: click each corner, Esc to stop"),
    (GraphicKind::Rect, Icon::Rectangle, "Rectangle: two corners"),
    (GraphicKind::Circle, Icon::Circle, "Circle: centre, then radius"),
    (GraphicKind::Arc, Icon::Arc, "Arc: centre, start, end. / takes the other way round"),
    (GraphicKind::Curve, Icon::Bezier, "Curve: start, its handle, end, its handle, and on from there. Esc to stop"),
    (GraphicKind::Ellipse, Icon::Ellipse, "Ellipse: two corners of the box around it"),
    (GraphicKind::EllipseArc, Icon::EllipseArc, "Elliptical arc: two corners of the box, then start and end"),
    (GraphicKind::Poly, Icon::Polygon, "Polygon: click each corner, Enter to close"),
];

const WRITTEN: [(Option<Plate>, Icon, &str); 5] = [
    (None, Icon::Text, "Text: click where it goes"),
    (Some(Plate::TextBox), Icon::TextBox, "Text box: two corners"),
    (Some(Plate::Table), Icon::Table, "Table: two corners, the further apart the more cells"),
    (Some(Plate::Barcode), Icon::Barcode, "Barcode: click its middle. Its type and size are in Properties"),
    (Some(Plate::Point), Icon::Point, "Point: click where it goes. A mark to snap to, not made on the board"),
];
/// The text of the tool in hand.
fn words(tools: &Tools) -> String {
    match tools.mode() {
        Mode::Text(t) | Mode::Plate(_, t) => t.clone(),
        _ => String::new(),
    }
}
fn writing(what: Option<Plate>, text: String) -> Mode {
    what.map_or(Mode::Text(text.clone()), |p| Mode::Plate(p, text))
}

const KINDS: [(Kind, Icon, &str); 5] = [
    (Kind::Aligned, Icon::Dimension, "Between two points: click both, then where its line goes"),
    (Kind::Orthogonal, Icon::Angle90, "Across or up and down: click two points, then where its line goes"),
    (Kind::Radial, Icon::Arc, "Radius: click the centre, then the circle"),
    (Kind::Leader, Icon::Label, "Leader: click what it points at, then beside its text"),
    (Kind::Center, Icon::Origin, "Centre mark: click the centre, then how far it reaches"),
];

impl Opt {
    pub fn label(&self) -> &'static str {
        match self {
            Layer => "Layer",
            Width => "Line width",
            Text => "Text",
            Height => "Height",
            TrackWidth => "Track width",
            Target => "Length",
            BumpSpacing => "Spacing",
            BumpHeight => "Height",
            Partner => "Match the other half",
            Both => "Both halves together",
            PairWidth => "Pair width",
            PairGap => "Pair gap",
            ViaSize => "Via size",
            ViaDrill => "Via drill",
            Net => "Net",
            Name => "Name",
            Priority => "Priority",
            Clearance => "Clearance",
            MinWidth => "Minimum width",
            ThermalGap => "Thermal gap",
            Spoke => "Spoke width",
            Shape(_) => "Shape",
            Written(Some(Plate::Barcode)) => "Text of the barcode",
            Written(_) => "Text",
            Measures(_) => "Kind",
            Around(_) => "Obstacles",
            PairsStay => "Keep pairs together",
            RemoveLoops => "Remove loops",
            Also(_) => "Layers",
            Another => "Another layer",
            Solid => "Solid pads",
            FillPolygon => "Fill",
            ClassSizes => "Net class sizes",
            RuleArea(_) => "Rule area",
            NoTracks => "Tracks",
            NoVias => "Vias",
            NoPads => "Pads",
            NoCopper => "Copper",
            NoFootprints => "Footprints",
        }
    }
    fn size<'a>(&self, tools: &'a mut Tools) -> Option<&'a mut f64> {
        Some(match self {
            Width => &mut tools.graphic_width,
            Height => &mut tools.text_height,
            TrackWidth => &mut tools.rules.width,
            Target => &mut tools.tune.target,
            BumpSpacing => &mut tools.tune.spacing,
            BumpHeight => &mut tools.tune.height,
            PairWidth => &mut tools.rules.pair_width,
            PairGap => &mut tools.rules.pair_gap,
            ViaSize => &mut tools.rules.via_size,
            ViaDrill => &mut tools.rules.via_drill,
            Clearance => &mut tools.zone.clearance,
            MinWidth => &mut tools.zone.min_thickness,
            ThermalGap => &mut tools.zone.thermal_gap,
            Spoke => &mut tools.zone.thermal_bridge,
            _ => return None,
        })
    }
    pub fn is_size(&self) -> bool {
        self.size(&mut Tools::default()).is_some()
    }
    /// What it is set to, as the person would type it.
    pub fn value(&self, tools: &mut Tools, mils: bool) -> String {
        if *self == Width && tools.layer == NOTES && tools.graphic_width == 0. {
            return "default".into();
        }
        if let Some(mm) = self.size(tools) {
            return shown(*mm, mils);
        }
        match self {
            Layer => tools.layer.clone(),
            Text | Written(_) => words(tools),
            Net => tools.zone.net.clone(),
            Name => tools.zone.name.clone(),
            Priority => tools.zone.priority.to_string(),
            _ => String::new(),
        }
    }
    /// Take what was typed. Nothing changes when it makes no sense.
    pub fn set(&self, tools: &mut Tools, value: &str) -> Result<(), String> {
        let value = value.trim();
        // One of the board's own sizes: a via with its hole, a pair with its gap.
        if let (Some((size, other)), ViaSize | PairWidth) = (value.split_once('/'), self) {
            let (size, other) = (length(size)?, length(other)?);
            if size <= 0. || other <= 0. || *self == ViaSize && other >= size {
                return Err("A via must be wider than its drill".into());
            }
            let rules = &mut tools.rules;
            if *self == ViaSize {
                (rules.via_size, rules.via_drill) = (size, other);
            } else {
                (rules.pair_width, rules.pair_gap) = (size, other);
            }
            tools.own_sizes = true;
            return Ok(());
        }
        if self.size(tools).is_some() {
            // A line on a sheet can be as wide as the project says.
            let own = *self == Width && tools.layer == NOTES;
            let mm = if own && matches!(value, "" | "default") { 0. } else { length(value)? };
            if mm < 0. || mm == 0. && !own && !matches!(self, Clearance | Target) {
                return Err(format!("{} must be more than zero", self.label()));
            }
            let (size, drill) = (tools.rules.via_size, tools.rules.via_drill);
            if *self == ViaSize && mm <= drill || *self == ViaDrill && mm >= size {
                return Err("A via must be wider than its drill".into());
            }
            if let Some(field) = self.size(tools) {
                *field = mm;
            }
            tools.own_sizes |= matches!(self, TrackWidth | PairWidth | PairGap | ViaSize | ViaDrill);
            return Ok(());
        }
        match self {
            Layer => tools.layer = value.into(),
            Text | Written(_) if value.is_empty() => return Err("The text is empty".into()),
            Text => {
                let what = if let Mode::Plate(p, _) = tools.mode() { Some(*p) } else { None };
                tools.set_mode(writing(what, value.into()));
            }
            Written(what) => tools.set_mode(writing(*what, value.into())),
            Net => tools.zone.net = value.into(),
            Another if value.is_empty() || Also(value.into()).on(tools) => {}
            Another => tools.zone.layers.push(value.into()),
            Name => tools.zone.name = value.into(),
            Priority => {
                tools.zone.priority = value.parse().map_err(|_| format!("{value} is not a whole number"))?;
            }
            _ => {}
        }
        Ok(())
    }
    /// Switch it. `false` for one that is typed instead.
    pub fn press(&self, tools: &mut Tools) -> bool {
        fn flip(on: &mut bool) {
            *on = !*on;
        }
        match self {
            Shape(kind) => tools.set_mode(Mode::Graphic(*kind)),
            Written(what) => {
                let text = words(tools);
                // All but a table have to be given a text first.
                if text.is_empty() && !matches!(what, Some(Plate::Table | Plate::Point)) {
                    return false;
                }
                tools.set_mode(writing(*what, text));
            }
            Measures(kind) => tools.set_mode(Mode::Dimension(*kind)),
            Around(way) => tools.way = *way,
            PairsStay => flip(&mut tools.alone),
            RemoveLoops => flip(&mut tools.keep_loops),
            ClassSizes => tools.own_sizes = !tools.own_sizes,
            Partner => {
                flip(&mut tools.tune.partner);
                tools.tune.pair = false;
            }
            Both => {
                flip(&mut tools.tune.pair);
                tools.tune.partner = false;
            }
            Also(layer) if *layer == tools.layer => {
                // The zone moves to another of its layers. It always has one.
                if !tools.zone.layers.is_empty() {
                    tools.layer = tools.zone.layers.remove(0);
                }
            }
            Also(layer) => match tools.zone.layers.iter().position(|l| l == layer) {
                Some(i) => {
                    tools.zone.layers.remove(i);
                }
                None => tools.zone.layers.push(layer.clone()),
            },
            FillPolygon => flip(&mut tools.fill_polygon),
            Solid => flip(&mut tools.zone.solid),
            RuleArea(on) => tools.zone.keepout = on.then(|| tools.zone.keepout.clone().unwrap_or_default()),
            NoTracks | NoVias | NoPads | NoCopper | NoFootprints => {
                let no = tools.zone.keepout.get_or_insert_with(Keepout::default);
                flip(match self {
                    NoTracks => &mut no.tracks,
                    NoVias => &mut no.vias,
                    NoPads => &mut no.pads,
                    NoCopper => &mut no.copper,
                    _ => &mut no.footprints,
                });
            }
            _ => return false,
        }
        true
    }
    fn on(&self, tools: &Tools) -> bool {
        let no = tools.zone.keepout.as_ref();
        match self {
            Shape(kind) => *tools.mode() == Mode::Graphic(*kind),
            Measures(kind) => *tools.mode() == Mode::Dimension(*kind),
            Around(way) => tools.way == *way,
            PairsStay => !tools.alone,
            RemoveLoops => !tools.keep_loops,
            ClassSizes => !tools.own_sizes,
            Partner => tools.tune.partner,
            Both => tools.tune.pair,
            Also(layer) => tools.layer == *layer || tools.zone.layers.contains(layer),
            Solid => tools.zone.solid,
            FillPolygon => tools.fill_polygon,
            RuleArea(on) => no.is_some() == *on,
            NoTracks => no.is_some_and(|n| n.tracks),
            NoVias => no.is_some_and(|n| n.vias),
            NoPads => no.is_some_and(|n| n.pads),
            NoCopper => no.is_some_and(|n| n.copper),
            NoFootprints => no.is_some_and(|n| n.footprints),
            _ => false,
        }
    }
}

pub(super) fn shown(mm: f64, mils: bool) -> String {
    let (n, unit) = if mils { (mm / 0.0254, "mil") } else { (mm, "mm") };
    // Rounded to the nanometre KiCad stores, without trailing zeros.
    let digits = if mils { 1e5 } else { 1e6 };
    format!("{} {unit}", (n * digits).round() / digits)
}

/// The typed settings of the tool in hand, in the order Tab goes through them.
pub fn typed(tools: &Tools, board: bool) -> Vec<Opt> {
    let mut out = match tools.mode() {
        Mode::Graphic(_) => vec![Layer, Width],
        Mode::Text(_) | Mode::Plate(Plate::Barcode, _) => vec![Text, Layer, Height],
        Mode::Plate(Plate::TextBox, _) => vec![Text, Layer, Height, Width],
        Mode::Plate(Plate::Table, _) => vec![Layer, Height, Width],
        Mode::Plate(Plate::Point, _) => vec![Layer],
        Mode::Dimension(_) => vec![Layer],
        Mode::Route => vec![TrackWidth, ViaSize, ViaDrill],
        Mode::Tune if tools.tune.partner => vec![BumpSpacing, BumpHeight],
        Mode::Tune => vec![Target, BumpSpacing, BumpHeight],
        Mode::Pair => vec![PairWidth, PairGap, ViaSize, ViaDrill],
        Mode::Via => vec![ViaSize, ViaDrill],
        Mode::Zone if !board => vec![],
        Mode::Zone if tools.zone.keepout.is_some() => vec![Name],
        Mode::Zone if !tools.layer.ends_with(".Cu") => vec![MinWidth, Name],
        Mode::Zone => vec![Net, Clearance, MinWidth, ThermalGap, Spoke, Priority, Name],
        _ => vec![],
    };
    out.retain(|o| (board || *o != Layer) && !(tools.zone.solid && matches!(o, ThermalGap | Spoke)));
    out
}

/// The layers without copper that a zone on one of them can cover besides those it has, as in `KiCad`'s dialog.
pub fn other_layers(tools: &Tools, layers: &[LayerInfo]) -> Vec<String> {
    layers.iter().filter(|l| !l.copper && !Also(l.name.clone()).on(tools)).map(|l| l.name.clone()).collect()
}

pub type OptCallback = Rc<dyn Fn(Opt, &mut Window, &mut App)>;

/// `None` for a tool without settings.
pub fn render(
    tools: &mut Tools,
    layers: &[LayerInfo],
    board: bool,
    mils: bool,
    theme: &Theme,
    on: &OptCallback,
) -> Option<impl IntoElement + use<>> {
    let fields = typed(tools, board);
    if fields.is_empty() {
        return None;
    }
    let values: Vec<_> = fields.into_iter().map(|o| {
        let value = o.value(tools, mils);
        (if o == Net { crate::engine::net_shown(&value) } else { value }, o)
    }).collect();
    let tools = &*tools;
    let t = *theme;
    let press = |o: Opt| {
        let on = on.clone();
        move |_: &MouseDownEvent, window: &mut Window, cx: &mut App| on(o.clone(), window, cx)
    };
    let id = |o: &Opt| ElementId::Name(format!("opt-{o:?}").into());
    let group = || div().flex().flex_none().items_center().gap_1();
    let rule = || div().w(px(1.)).h(px(18.)).flex_none().bg(t.line());
    let swatch = |name: &str| div().size(px(10.)).flex_none().bg(layer_color(name));
    let check = |o: Opt, label: SharedString, tip: String, colour: Option<Div>| {
        let ticked = o.on(tools);
        group()
            .id(id(&o))
            .px_1()
            .h(px(22.))
            .cursor_pointer()
            .hover(move |s| s.bg(t.hover()))
            .tooltip(tooltip(tip, None, t))
            .on_mouse_down(MouseButton::Left, press(o))
            .child(
                div()
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .border_color(if ticked { t.accent() } else { t.rule() })
                    .bg(if ticked { t.accent() } else { t.bg() })
                    .when(ticked, |d| d.child(icon(Icon::Check).size(px(12.)).text_color(t.on_accent()))),
            )
            .children(colour)
            .child(label)
    };
    let mut bar = div()
        .id("tool-options")
        .occlude()
        .cursor(CursorStyle::Arrow)
        .w_full()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_x_2()
        .gap_y_1()
        .px_2()
        .py_1()
        .bg(t.panel())
        .border_b_1()
        .border_color(t.line())
        .text_size(px(11.))
        .text_color(t.text());
    if let Mode::Graphic(kind) = *tools.mode() {
        let shapes = SHAPES.iter().map(|&(k, image, tip)| {
            icon_button(id(&Shape(k)), image, tip, "", k == kind, theme)
                .size(px(24.))
                .on_mouse_down(MouseButton::Left, press(Shape(k)))
        });
        bar = bar.child(group().gap(px(2.)).children(shapes)).child(rule());
        if !board && kind == GraphicKind::Poly {
            bar = bar.child(check(FillPolygon, FillPolygon.label().into(), "Fill the polygon with its outline color".into(), None));
        }
    }
    let written = match tools.mode() {
        Mode::Text(_) => Some(None),
        Mode::Plate(p, _) => Some(Some(*p)),
        _ => None,
    };
    if let Some(now) = written {
        let kinds = WRITTEN.iter().filter(|(kind, _, _)| board || !matches!(kind, Some(Plate::Barcode | Plate::Point))).map(|&(k, image, tip)| {
            icon_button(id(&Written(k)), image, tip, "", k == now, theme)
                .size(px(24.))
                .on_mouse_down(MouseButton::Left, press(Written(k)))
        });
        bar = bar.child(group().gap(px(2.)).children(kinds)).child(rule());
    }
    if let Mode::Dimension(kind) = *tools.mode() {
        let kinds = KINDS.iter().map(|&(k, image, tip)| {
            icon_button(id(&Measures(k)), image, tip, "", k == kind, theme)
                .size(px(24.))
                .on_mouse_down(MouseButton::Left, press(Measures(k)))
        });
        bar = bar.child(group().gap(px(2.)).children(kinds)).child(rule());
    }
    if matches!(tools.mode(), Mode::Route | Mode::Pair) {
        let ways = [
            (Way::Walk, Icon::Angle45, "Walk around what is in the way"),
            (Way::Shove, Icon::PushShove, "Push other tracks and vias aside"),
            (Way::Free, Icon::Warning, "Go straight through and leave violations to the rules check"),
        ];
        let ways = ways.into_iter().map(|(way, image, tip)| {
            icon_button(id(&Around(way)), image, tip, "", Around(way).on(tools), theme)
                .size(px(24.))
                .on_mouse_down(MouseButton::Left, press(Around(way)))
        });
        bar = bar.child(group().gap(px(2.)).children(ways)).child(rule());
        bar = bar.child(check(ClassSizes, ClassSizes.label().into(), "Take widths and vias from the net's class".into(), None));
        let tip = "Dragging a track of a differential pair moves the other half along";
        bar = bar.child(check(PairsStay, PairsStay.label().into(), tip.into(), None));
        let tip = "Remove redundant tracks when a new route connects the same points";
        bar = bar.child(check(RemoveLoops, RemoveLoops.label().into(), tip.into(), None));
    }
    if *tools.mode() == Mode::Tune {
        let tip = "Make the shorter half of a differential pair as long as the other";
        bar = bar.child(check(Partner, Partner.label().into(), tip.into(), None));
        let tip = "Make both halves of a differential pair longer, side by side";
        bar = bar.child(check(Both, Both.label().into(), tip.into(), None)).child(rule());
    }
    if *tools.mode() == Mode::Zone {
        let kinds = [
            (false, Icon::Zone, "Zone: filled, and on copper joined to a net"),
            (true, Icon::Keepout, "Rule area: keeps things out"),
        ];
        let kinds = kinds.map(|(area, image, tip)| {
            icon_button(id(&RuleArea(area)), image, tip, "", RuleArea(area).on(tools), theme)
                .size(px(24.))
                .on_mouse_down(MouseButton::Left, press(RuleArea(area)))
        });
        bar = bar.child(group().gap(px(2.)).children(kinds)).child(rule());
        if tools.zone.keepout.is_some() {
            let no = [NoTracks, NoVias, NoPads, NoCopper, NoFootprints];
            bar = bar.child(div().text_color(t.dim()).child("Keep out")).children(no.map(|o| {
                let label = o.label();
                check(o, label.into(), format!("Allow no {} here", label.to_lowercase()), None)
            }));
            bar = bar.child(rule());
        }
    }
    for (value, o) in values {
        let empty = value.is_empty();
        let missing = if o == Net { "no net" } else { "none" };
        bar = bar.child(
            group().child(div().text_color(t.dim()).child(o.label())).child(
                group()
                    .id(id(&o))
                    .px(px(6.))
                    .h(px(22.))
                    .max_w(px(180.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .bg(t.bg())
                    .border_1()
                    .border_color(t.rule())
                    .text_color(if empty { t.faint() } else { t.text() })
                    .hover(move |s| s.border_color(t.accent()))
                    .on_mouse_down(MouseButton::Left, press(o.clone()))
                    .when(o == Layer, |d| d.child(swatch(&value)))
                    .child(if empty { missing.to_string() } else { value }),
            ),
        );
    }
    if *tools.mode() == Mode::Zone {
        if tools.zone.keepout.is_none() && tools.layer.ends_with(".Cu") {
            bar = bar.child(check(Solid, Solid.label().into(), "Join pads without thermal spokes".into(), None));
        }
        bar = bar.child(rule()).child(div().text_color(t.dim()).child("Layers"));
        // All of copper; of the many others only this one, its like on the other side and what is ticked.
        let copper = tools.layer.ends_with(".Cu");
        let side = |l: &str| l.split_once('.').filter(|p| matches!(p.0, "F" | "B")).map(|p| p.1.to_owned());
        let like = |l: &str| l == tools.layer || side(l).is_some_and(|s| side(&tools.layer) == Some(s)) || tools.zone.layers.iter().any(|t| t == l);
        bar = bar.children(layers.iter().filter(|l| l.copper == copper && (copper || like(&l.name))).map(|l| {
            let tip = format!("Cover {}", l.name);
            check(Also(l.name.clone()), l.name.clone().into(), tip, Some(swatch(&l.name)))
        }));
        // KiCad keeps things out of copper only.
        if !copper && tools.zone.keepout.is_none() && !other_layers(tools, layers).is_empty() {
            let add = icon_button(id(&Another), Icon::Plus, "Cover another layer", "", false, theme).size(px(22.));
            bar = bar.child(add.on_mouse_down(MouseButton::Left, press(Another)));
        }
    }
    Some(bar)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn polygon_fill_switch_is_independent_of_zone_settings() {
        let mut tools = Tools::default();
        let pads = Solid.on(&tools);
        assert!(!FillPolygon.on(&tools));
        assert!(FillPolygon.press(&mut tools));
        assert!(FillPolygon.on(&tools));
        assert_eq!(Solid.on(&tools), pads);
    }

    #[test]
    fn loop_removal_defaults_on_and_is_shared_by_single_and_pair_routing() {
        let mut tools = Tools::default();
        tools.set_mode(Mode::Route);
        assert!(RemoveLoops.on(&tools));
        assert!(RemoveLoops.press(&mut tools));
        tools.set_mode(Mode::Pair);
        assert!(!RemoveLoops.on(&tools));
        assert!(RemoveLoops.press(&mut tools));
        assert!(!tools.keep_loops);
    }

    #[test]
    fn typed_settings_read_back_and_refuse_nonsense() {
        let mut tools = Tools::default();
        for mode in [Mode::Zone, Mode::Route, Mode::Pair, Mode::Tune, Mode::Text("a".into()), Mode::Graphic(GraphicKind::Arc)] {
            tools.set_mode(mode);
            for o in typed(&tools, true) {
                for mils in [false, true] {
                    let was = o.value(&mut tools, mils);
                    o.set(&mut tools, &was).unwrap();
                    assert_eq!(o.value(&mut tools, mils), was, "{o:?}");
                }
            }
        }
        Width.set(&mut tools, "10 mil").unwrap();
        assert_eq!(Width.value(&mut tools, false), "0.254 mm");
        assert!(Width.set(&mut tools, "0").is_err());
        assert!(Clearance.set(&mut tools, "0").is_ok());
        assert!(ViaSize.set(&mut tools, "0.1").is_err());
        ViaSize.set(&mut tools, "0.5 mm / 0.2 mm").unwrap();
        assert_eq!((tools.rules.via_size, tools.rules.via_drill), (0.5, 0.2));
        assert!(ViaSize.set(&mut tools, "0.2 / 0.5").is_err());
        assert!(Priority.set(&mut tools, "-1").is_err());
        assert_eq!(Width.value(&mut tools, false), "0.254 mm");
    }

    #[test]
    fn a_zone_always_keeps_a_layer() {
        let mut tools = Tools::default();
        let press = |tools: &mut Tools, l: &str| Also(l.into()).press(tools);
        press(&mut tools, "F.Cu");
        assert_eq!((tools.layer.as_str(), tools.zone.layers.len()), ("F.Cu", 0));
        press(&mut tools, "B.Cu");
        assert!(Also("B.Cu".into()).on(&tools) && Also("F.Cu".into()).on(&tools));
        press(&mut tools, "F.Cu");
        assert_eq!((tools.layer.as_str(), tools.zone.layers.len()), ("B.Cu", 0));
    }

    #[test]
    fn a_zone_without_copper_covers_any_layers_like_it() {
        let layers = ["F.Cu", "F.SilkS", "B.SilkS", "User.1", "User.2"];
        let layers = layers.map(|l| LayerInfo { id: 0, name: l.into(), color: 0, copper: l.ends_with(".Cu") });
        let mut tools = Tools::default();
        tools.layer = "F.SilkS".into();
        tools.set_mode(Mode::Zone);
        assert!(!Another.press(&mut tools));
        assert_eq!(other_layers(&tools, &layers), ["B.SilkS", "User.1", "User.2"]);
        Another.set(&mut tools, "User.2").unwrap();
        Another.set(&mut tools, "User.2").unwrap();
        Another.set(&mut tools, "F.SilkS").unwrap();
        Another.set(&mut tools, "").unwrap();
        assert_eq!((tools.layer.as_str(), tools.zone.layers.clone()), ("F.SilkS", vec!["User.2".to_owned()]));
        assert_eq!(other_layers(&tools, &layers), ["B.SilkS", "User.1"]);
    }

    #[test]
    fn a_rule_area_starts_from_the_usual_limits() {
        let mut tools = Tools::default();
        tools.set_mode(Mode::Zone);
        RuleArea(true).press(&mut tools);
        assert_eq!(typed(&tools, true), [Name]);
        assert!(NoCopper.on(&tools) && !NoFootprints.on(&tools));
        NoCopper.press(&mut tools);
        assert!(!NoCopper.on(&tools));
        RuleArea(false).press(&mut tools);
        assert!(typed(&tools, true).contains(&Net));
    }
}
