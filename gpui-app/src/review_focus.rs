//! What an agent asks a person to look at: some nets, some parts and notes on them.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewFocus {
    pub title: Option<String>,
    /// Exact names, a name's last part when only one net has it, or a pattern with `*`.
    pub nets: Vec<String>,
    #[serde(alias = "footprints", alias = "symbols")]
    pub refs: Vec<String>,
    /// Full names of nets that stay in the list but are not lit for now.
    pub hidden: Vec<String>,
    pub callouts: Vec<Callout>,
    /// How much of everything else stays visible, from 0 to 1.
    pub dim_others: f32,
    pub zoom: bool,
    pub margin_mm: f64,
    pub ratsnest: bool,
    #[serde(alias = "drc_markers")]
    pub markers: bool,
    /// Names and colours in a picture. The window has its banner for that.
    pub legend: bool,
}
impl Default for ReviewFocus {
    fn default() -> Self {
        Self {
            title: None,
            nets: vec![],
            refs: vec![],
            hidden: vec![],
            callouts: vec![],
            dim_others: 0.18,
            zoom: true,
            margin_mm: 3.,
            ratsnest: true,
            markers: true,
            legend: true,
        }
    }
}

/// A note at a point, or on a part (`U3`), pad (`U3.5`) or net.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Callout {
    #[serde(alias = "x_mm")]
    pub x: Option<f64>,
    #[serde(alias = "y_mm")]
    pub y: Option<f64>,
    #[serde(rename = "ref", alias = "anchor")]
    pub part: Option<String>,
    pub net: Option<String>,
    #[serde(alias = "text")]
    pub label: String,
}

/// Whether `name` is meant by `pattern`, in which `*` stands for anything.
pub(crate) fn glob(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = name.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let mut last = None;
    for part in parts {
        if let Some(part) = last.replace(part) {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
    }
    last.map_or(rest.is_empty(), |end| rest.ends_with(end))
}

#[test]
fn requests_need_no_field_and_patterns_match() {
    let focus: ReviewFocus =
        serde_json::from_str(r#"{"footprints":["U3"],"callouts":[{"ref":"U3.5","label":"Check"},{"x":1,"y":2,"label":"a"}]}"#).unwrap();
    assert_eq!((focus.refs.len(), focus.dim_others, focus.callouts[0].part.as_deref()), (1, 0.18, Some("U3.5")));
    assert_eq!(serde_json::from_str::<ReviewFocus>("{}").unwrap(), ReviewFocus::default());
    for (p, n, yes) in [("USB_*", "USB_DP", true), ("*_DP", "/hub/USB_DP", true), ("*USB*P", "/USB_DP", true), ("a*b", "ab", true),
        ("USB_*", "/USB_DP", false), ("a", "ab", false), ("a*b*", "acb", true), ("*aa", "a", false)] {
        assert_eq!(glob(p, n), yes, "{p} {n}");
    }
}
