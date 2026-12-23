//! Run this opt-in visual test on a private X display with a disposable HOME.
//! Set KB_TEST_BOARD to a board and optionally KB_TEST_AGENTS=1 to exercise
//! two actor histories during a human move. No document is ever saved.
#![cfg(target_os = "linux")]

use gpui::{
    AppContext, Application, Bounds, Context, IntoElement, Render, Window, WindowBounds,
    WindowOptions, point, px, size,
};
use kicad_blood_gpui::{
    canvas::{self, Presence, Rect, Scene, Viewport, XY},
    editors::tools::{Edit, Picker, Tools},
    engine::Document,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Board {
    view: Viewport,
    scene: Scene,
    opened: Instant,
    reported: bool,
    actors: bool,
    doc: Document,
    tool: Option<Tools>,
}
impl Render for Board {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.reported {
            let weak = cx.weak_entity();
            w.after_present(move |_, cx| {
                let _ = weak.update(cx, |s, cx| {
                    let stats = s.view.frame_stats();
                    if stats.complete && !s.reported {
                        s.reported = true;
                        eprintln!(
                            "First complete board presented after {:?}, {} items, {} draws",
                            s.opened.elapsed(),
                            stats.items,
                            stats.frames
                        );
                        if s.actors {
                            s.tool = Some(exercise_actors(&mut s.doc, &mut s.scene));
                            cx.notify();
                        }
                    }
                });
            });
        }
        canvas::render(&self.view, &self.scene)
    }
}

fn center([x, y, r, b]: Rect) -> XY {
    [(x + r) * 0.5, (y + b) * 0.5]
}

fn footprints(scene: &Scene, doc: &mut Document) -> BTreeMap<u64, Rect> {
    let mut groups = BTreeMap::new();
    for item in scene.items() {
        let [a, b, c, d] = item.bounds();
        groups
            .entry(item.id)
            .and_modify(|bbox: &mut Rect| {
                let [x, y, r, h] = *bbox;
                *bbox = [x.min(a), y.min(b), r.max(c), h.max(d)];
            })
            .or_insert([a, b, c, d]);
    }
    groups.retain(|&id, _| {
        doc.kind(id)
            .is_ok_and(|(kind, locked)| kind.eq_ignore_ascii_case("footprint") && !locked)
    });
    groups
}

struct Pick<'a>(&'a mut Document);
impl Picker for Pick<'_> {
    fn hit(&mut self, at: XY) -> Option<u64> {
        self.0.hit(at, 0.1).unwrap()
    }
    fn connects(&mut self, at: XY) -> bool {
        self.0.connects(at).unwrap()
    }
    fn within(&mut self, _: Rect, _: bool) -> Vec<u64> {
        unreachable!("no marquee")
    }
}

fn exercise_actors(doc: &mut Document, scene: &mut Scene) -> Tools {
    let mut parts = footprints(scene, doc);
    let [x, y, r, b] = scene.bounds();
    let large: BTreeMap<_, _> = parts
        .iter()
        .filter(|(_, area)| {
            let [l, t, r, b] = **area;
            (r - l).min(b - t) > 4.
        })
        .map(|(&id, &area)| (id, area))
        .collect();
    if large.len() >= 3 {
        parts = large;
    }
    let mut choose = |u: f64, v: f64| {
        let id = *parts
            .iter()
            .min_by_key(|(_, bounds)| {
                let [a, c] = center(**bounds);
                let distance = (a - x - u * (r - x)).hypot(c - y - v * (b - y));
                (distance * 1e6) as u64
            })
            .expect("three unlocked footprints required")
            .0;
        (id, parts.remove(&id).unwrap())
    };
    let (human, bounds) = choose(0.5, 0.5);
    let mut tools = Tools::default();
    tools.selection.insert(human);
    let [a, c] = center(bounds);
    tools.moved([a, c], 0.01);
    tools.pick_up(false, false, &mut Pick(doc));
    tools.moved([a + 2., c + 1.], 0.01);
    scene.selected.insert(human);
    scene.overlay = tools.preview(scene.items(), 10., &|_| 0xffffffff);
    assert!(!scene.overlay.is_empty());
    scene.presence.push(Presence {
        actor: "You / Move".into(),
        bounds: [
            bounds[0] + 2.,
            bounds[1] + 1.,
            bounds[2] + 2.,
            bounds[3] + 1.,
        ],
        color: 0xffe26aff,
        active: true,
    });
    for (name, (id, [a, c, d, e]), dx) in [
        ("agent-power", choose(0.23, 0.32), 0.1),
        ("agent-rf", choose(0.77, 0.65), -0.1),
    ] {
        let before = doc.text().unwrap();
        doc.apply_actor(
            name,
            &Edit::Move {
                ids: vec![id],
                delta: [dx, 0.],
            },
        )
        .unwrap();
        assert_ne!(doc.text().unwrap(), before);
        let after = doc.scene().unwrap();
        let updated: Vec<_> = after
            .items()
            .iter()
            .filter(|i| i.id == id)
            .cloned()
            .collect();
        assert!(
            !updated.is_empty(),
            "moving an existing footprint must retain its id"
        );
        scene.apply_delta(&[], updated);
        scene.presence.push(Presence {
            actor: name.into(),
            bounds: [a - 1., c - 1., d + 1., e + 1.],
            color: 0,
            active: true,
        });
        assert!(tools.busy() && scene.selected.contains(&human));
        assert_eq!(scene.selection_bounds(), Some(bounds));
    }
    tools
}

#[test]
#[ignore = "real Blood library, KB_TEST_BOARD and private X11 display required"]
fn present_board() {
    let path = PathBuf::from(std::env::var_os("KB_TEST_BOARD").expect("KB_TEST_BOARD"));
    let agents = std::env::var("KB_TEST_AGENTS").as_deref() == Ok("1");
    let hold = std::env::var("KB_TEST_HOLD_MS")
        .ok()
        .map(|v| v.parse().unwrap())
        .unwrap_or(3000);
    let success = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = success.clone();
    Application::new().run(move |cx| {
        let opened = Instant::now();
        let mut doc = Document::open(&path).unwrap();
        let scene = doc.scene().unwrap();
        assert!(!scene.items().is_empty());
        eprintln!(
            "Built {} board primitives in {:?}",
            scene.items().len(),
            opened.elapsed()
        );

        let mut view = Viewport::default();
        view.fit(scene.bounds());
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1500.), px(950.)));
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_, cx| {
                    cx.new(|_| Board {
                        view,
                        scene,
                        opened,
                        reported: false,
                        actors: agents,
                        doc,
                        tool: None,
                    })
                },
            )
            .unwrap();
        cx.activate(true);
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(Duration::from_millis(hold))
                .await;
            let _ = cx.update(|cx| {
                success.set(window.read(cx).is_ok_and(|b| {
                    b.reported
                        && b.view.frame_stats().first_complete.is_some()
                        && (!agents
                            || (b.scene.presence.len() == 3
                                && b.tool.as_ref().is_some_and(Tools::busy)))
                }));
                cx.quit();
            });
        })
        .detach();
    });
    assert!(observed.get(), "no complete board presentation");
}
