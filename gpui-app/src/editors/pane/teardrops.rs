//! Edit Teardrops: which pads, vias and tracks have them, and how they look. The settings go into
//! the board and its project, and a refill then makes the copper anew.
use super::*;
use crate::engine::{length, net_shown, teardrops::{self, Change, Site, Style, Values, share}};

#[derive(Default)]
pub(super) struct Drops {
    sites: Vec<Site>,
    ticks: [bool; 5],
    /// Of round ones and of the others, from Board Setup.
    usual: [Style; 2],
    /// Whether those of tracks are on now: at their ends and at T-junctions.
    tracks: [bool; 2],
}
impl Drops {
    pub(super) fn read(doc: &mut crate::engine::Document) -> Result<Self, String> {
        let project = board_setup::project_of(doc.path())?;
        let of = |i| Style::of_project(&project, i);
        Ok(Self {
            sites: doc.drop_sites()?,
            ticks: teardrops::ticks(&project),
            usual: [of(0), of(1)],
            tracks: [of(teardrops::TRACK).on, of(teardrops::JUNCTION).on],
        })
    }
    pub(super) fn nets(&self) -> impl Iterator<Item = String> + '_ {
        self.sites.iter().map(|s| s.net.clone()).filter(|n| !n.is_empty())
    }
}

const DO: &str = "Teardrops";
const WHAT: [&str; 4] = ["add, as Board Setup has them", "add, with the values below", "remove", "remove all on the board"];
const FOR: [&str; 5] = ["Vias", "Plated pads", "SMD pads", "Track to track, where a narrower one meets a wider one", "T-junctions of tracks"];
const HELD: &str = "Selected now, with the pads of selected footprints";
const ROUND: &str = "Round ones";
const HAVE: &str = "Those that have teardrops";
const FIGURES: [&str; 5] = ["Best length, %", "Maximum length", "Best width, %", "Maximum width", "Track width limit, %"];
const FLAGS: [&str; 3] = ["Curved edges", "Span two tracks", "Prefer zone connection"];

impl Form {
    pub(super) fn lay_out_drops(&mut self, copper: impl Iterator<Item = String>) {
        let nets: BTreeSet<String> = self.drops.nets().map(|n| net_shown(&n)).collect();
        let classes: BTreeSet<String> = self.classes.values().map(|c| c.class.clone()).filter(|c| !c.is_empty()).collect();
        self.one(DO, WHAT[0], WHAT[1..].iter().map(|w| w.to_string()));
        self.head("Of");
        for (name, on) in FOR.iter().zip(self.drops.ticks) {
            self.tick(*name, on);
        }
        self.head("Only those of pads and vias");
        if !self.selected.is_empty() {
            self.tick(HELD, false);
        }
        self.one("On net", "any", nets);
        self.one("In net class", "any", classes);
        self.one("On layer", "any", copper);
        self.tick(ROUND, false);
        self.tick(HAVE, false);
        let from = self.fields.len();
        self.head("Values, in % of the pad or via. Empty ones stay as they are");
        for name in FIGURES {
            self.fields.push(Field::new(name, Value::Text(TextBox::line(String::new()))));
        }
        for name in FLAGS {
            self.one(name, KEEP, ["yes".to_owned(), "no".to_owned()]);
        }
        for f in &mut self.fields[from..] {
            f.when = Some((DO, 1));
        }
    }
    fn doing(&self) -> usize {
        self.chosen(DO).and_then(|c| WHAT.iter().position(|w| *w == c)).unwrap_or(0)
    }
    fn sites(&self) -> Vec<&Site> {
        let all = self.doing() == 3;
        self.drops.sites.iter().filter(|s| all || {
            let sort = if s.pad.is_none() { 0 } else if s.plated { 1 } else { 2 };
            self.is(FOR[sort])
                && (!self.is(HELD) || self.selected.contains(&s.id))
                && self.chosen("On net").is_none_or(|n| net_shown(&s.net) == n)
                && self.chosen("In net class").is_none_or(|c| self.classes.get(&s.net).is_some_and(|k| k.class == c))
                && self.chosen("On layer").is_none_or(|l| s.layer == l)
                && (!self.is(ROUND) || s.round)
                && (!self.is(HAVE) || s.on)
        }).collect()
    }
    fn values(&self) -> Result<Values, String> {
        let of = |i: usize, read: fn(&str) -> Result<f64, String>| {
            let text = self.typed(FIGURES[i])?;
            if text.is_empty() { Ok(None) } else { read(text).map(Some).map_err(|e| format!("{}: {e}", FIGURES[i])) }
        };
        let flag = |i: usize| self.chosen(FLAGS[i]).map(|c| c == "yes");
        let v = Values {
            on: !self.is(HAVE),
            length: of(0, share)?,
            longest: of(1, length)?,
            width: of(2, share)?,
            widest: of(3, length)?,
            limit: of(4, share)?,
            curved: flag(0),
            two_tracks: flag(1),
            prefer_zone: flag(2),
        };
        if v == (Values { on: false, ..Default::default() }) { Err("Type or choose what to change".into()) } else { Ok(v) }
    }
    /// Whether those of tracks are on afterwards.
    fn tracks_after(&self) -> [bool; 2] {
        let doing = self.doing();
        std::array::from_fn(|i| if doing == 3 { false } else if self.is(FOR[3 + i]) { doing < 2 } else { self.drops.tracks[i] })
    }
    pub(super) fn drops_edit(&self) -> Result<(Edit, String), String> {
        let doing = self.doing();
        let change = match doing {
            0 => Change::Usual(Box::new(self.drops.usual)),
            1 => Change::Some(Box::new(self.values()?)),
            _ => Change::Off,
        };
        let sites: Vec<&Site> = self.sites().into_iter().filter(|s| doing < 2 || s.on).collect();
        let vias = sites.iter().filter(|s| s.pad.is_none()).count();
        let mut parts: Vec<String> = [(vias, "via"), (sites.len() - vias, "pad")].into_iter().filter(|p| p.0 > 0).map(|(n, one)| counted(n, one)).collect();
        let (was, now) = (self.drops.tracks, self.tracks_after());
        let ticked = |i: usize| self.is(FOR[3 + i]) && doing < 2 || was[i] != now[i];
        parts.extend([(0, "the ends of tracks"), (1, "T-junctions")].into_iter().filter(|p| ticked(p.0)).map(|p| p.1.to_owned()));
        if parts.is_empty() {
            return Err(if doing < 2 { "No pad or via is meant, and no kind of track end" } else { "None of these has teardrops" }.into());
        }
        let what = if doing < 2 { "Teardrops for" } else { "Removes the teardrops of" };
        let sites = sites.into_iter().map(|s| (s.id, s.pad)).collect();
        Ok((Edit::Teardrops { sites, change }, format!("{what} {}. Then the zones are filled", parts.join(", "))))
    }
    /// What is kept in the project: those of tracks, and what was ticked.
    pub(super) fn keep_drops(&self, board: &Path) -> Result<(), String> {
        let now = self.tracks_after();
        board_setup::change_project(board, |p| {
            for (i, target) in [teardrops::TRACK, teardrops::JUNCTION].into_iter().enumerate() {
                let style = Style::of_project(p, target);
                if style.on != now[i] {
                    Style { on: now[i], ..style }.put_in_project(p, target);
                }
            }
            teardrops::put_ticks(p, FOR.map(|f| self.is(f)), self.is(ROUND));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::{Change, DO, Edit, FIGURES, FLAGS, FOR, Form, HAVE, HELD, KEEP, Kind, ROUND, Site, Values, WHAT};

    fn form() -> Form {
        let site = |id, pad, plated, net: &str, layer: &str, round, on| Site { id, pad, plated, net: net.into(), layer: layer.into(), round, on };
        let mut f = blank(Kind::Drops);
        f.drops.sites = vec![
            site(1, None, true, "A", "F.Cu", true, false),
            site(2, Some(0), true, "A", "F.Cu", true, true),
            site(2, Some(1), true, "B", "F.Cu", false, false),
            site(3, Some(0), false, "B", "B.Cu", false, true),
        ];
        f.drops.ticks = [true, true, false, false, false];
        f.selected = [2].into();
        f.lay_out(&[("F.Cu".into(), true), ("B.Cu".into(), true)]);
        f
    }
    fn sites(f: &Form) -> Vec<(u64, Option<usize>)> {
        let Edit::Teardrops { sites, .. } = f.edit().unwrap().0 else { panic!() };
        sites
    }

    #[test]
    fn only_what_the_filters_let_through_is_meant() {
        let mut f = form();
        assert_eq!(sites(&f), [(1, None), (2, Some(0)), (2, Some(1))]);
        assert_eq!(f.edit().unwrap().1, "Teardrops for 1 via, 2 pads. Then the zones are filled");
        set(&mut f, HELD, "yes");
        set(&mut f, ROUND, "yes");
        assert_eq!(sites(&f), [(2, Some(0))]);
        set(&mut f, "On net", "B");
        assert!(f.edit().is_err());
        set(&mut f, FOR[3], "yes");
        assert_eq!(f.edit().unwrap().1, "Teardrops for the ends of tracks. Then the zones are filled");
        assert_eq!(f.tracks_after(), [true, false]);
        // Everything goes, whatever the filters say.
        set(&mut f, DO, WHAT[3]);
        f.drops.tracks = [true, true];
        assert_eq!(sites(&f), [(2, Some(0)), (3, Some(0))]);
        assert_eq!(f.tracks_after(), [false, false]);
    }
    #[test]
    fn values_that_are_left_empty_stay() {
        let mut f = form();
        set(&mut f, DO, WHAT[1]);
        set(&mut f, FIGURES[0], "40 %");
        set(&mut f, FIGURES[1], "20 mil");
        set(&mut f, FLAGS[0], "yes");
        let Edit::Teardrops { change: Change::Some(v), .. } = f.edit().unwrap().0 else { panic!() };
        assert_eq!(*v, Values { on: true, length: Some(0.4), longest: Some(0.508), curved: Some(true), ..Default::default() });
        set(&mut f, FIGURES[0], "140");
        assert!(f.edit().is_err());
        set(&mut f, FIGURES[0], "");
        set(&mut f, FIGURES[1], "");
        set(&mut f, FLAGS[0], KEEP);
        set(&mut f, HAVE, "yes");
        assert!(f.edit().is_err());
    }
}
