use super::{Rect, view::Transform};

/// One live lease in world mm. Actor identity is provided by the session.
/// The pane removes expired/revoked leases, never the paint callback.
#[derive(Clone, Debug, PartialEq)]
pub struct Presence {
    pub actor: String,
    pub bounds: Rect,
    /// Packed RRGGBBAA. Zero requests a stable actor colour.
    pub color: u32,
    /// An operation in progress gets a continuous outline and a filled dot.
    pub active: bool,
}

impl Presence {
    pub fn color_rgba(&self) -> u32 {
        if self.color != 0 {
            return self.color;
        }
        const PALETTE: [u32; 8] = [
            0x69d6ffff, 0xffaf68ff, 0xc79bffff, 0x72edbaff, 0xff8eacff, 0xc0e581ff, 0x9daeffff,
            0xffda75ff,
        ];
        let hash = self.actor.bytes().fold(2166136261u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(16777619)
        });
        PALETTE[(hash >> 24) as usize % PALETTE.len()]
    }
}

pub(super) struct Badge {
    pub region: Rect,
    pub label: String,
    pub rect: Rect,
    pub color: u32,
    pub active: bool,
}

pub(super) fn layout(actors: &[Presence], t: Transform, [x, y, w, h]: Rect) -> Vec<Badge> {
    let mut badges: Vec<Badge> = Vec::new();
    if w < 30. || h < 22. {
        return badges;
    }
    for actor in actors {
        let [x1, y1, x2, y2] = actor.bounds;
        if !actor.bounds.iter().all(|v| v.is_finite()) {
            continue;
        }
        let [a, b] = t.project([x1.min(x2), y1.min(y2)]);
        let [r, d] = t.project([x1.max(x2), y1.max(y2)]);
        if a > x + w || b > y + h || r < x || d < y {
            continue;
        }
        let mut label = String::new();
        let max = (w - 24.).min(168.);
        for ch in actor.actor.chars().filter(|c| !c.is_control()).take(30) {
            label.push(ch);
            if super::text_width(&label) * 9. > max {
                label.pop();
                break;
            }
        }
        let width = super::text_width(&label) * 9. + 22.;
        let left = a.clamp(x, x + w - width);
        let mut top = (b - 21.).clamp(y, y + h - 20.);
        for _ in 0..badges.len() {
            let Some(other) = badges.iter().find(|q| {
                let [l, u, r, d] = q.rect;
                left < r + 2. && left + width > l - 2. && top < d + 2. && top + 20. > u - 2.
            }) else {
                break;
            };
            top = if other.rect[3] + 22. <= y + h {
                other.rect[3] + 2.
            } else {
                y
            };
        }
        badges.push(Badge {
            region: [a - 3., b - 3., r + 3., d + 3.],
            label,
            rect: [left, top, left + width, top + 20.],
            color: actor.color_rgba(),
            active: actor.active,
        });
    }
    badges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Item, Scene, Shape};

    fn peers() -> Vec<Presence> {
        ["agent-power", "agent-rf"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| Presence {
                actor: name.to_string(),
                bounds: [0., 0., 3. + i as f64, 4.],
                color: 0,
                active: i == 0,
            })
            .collect()
    }
    fn pad(id: u64, x: f64) -> Item {
        Item {
            id,
            layer: 0,
            color: 0xaabbeeff,
            shape: Shape::Circle([x, 0.], 0.3, 0.),
        }
    }
    #[test]
    fn badges_avoid_each_other_and_stay_screen_sized() {
        let peers = peers();
        let positioned = |scale| {
            layout(
                &peers,
                Transform {
                    scale,
                    offset: [20., 40.],
                },
                [0., 0., 300., 200.],
            )
        };
        let labels = positioned(10.);
        assert_eq!(labels.len(), 2);
        assert_ne!(labels[0].color, labels[1].color);
        assert!(labels[0].rect[3] < labels[1].rect[1]);
        assert_eq!(labels[0].rect, positioned(100.)[0].rect);
        assert!(
            layout(
                &peers,
                Transform {
                    scale: 1.,
                    offset: [500.; 2]
                },
                [0., 0., 300., 200.]
            )
            .is_empty()
        );
    }

    #[test]
    fn multi_piece_replacement_keeps_z_order_and_removes_only_deleted_selection() {
        let mut scene = Scene::new(vec![pad(1, 0.), pad(2, 1.), pad(1, 2.), pad(3, 3.)]);
        let snapshot = scene.clone();
        scene.selected.extend([1, 2, 3]);
        scene.highlighted.extend([1, 2]);
        scene.presence = peers();
        scene.apply_delta(&[1, 2], vec![pad(1, 5.), pad(1, 6.), pad(4, 7.)]);
        assert_eq!(
            scene.items().iter().map(|i| i.id).collect::<Vec<_>>(),
            [1, 1, 3, 4]
        );
        assert_eq!(scene.bounds(), [2.7, -0.3, 7.3, 0.3]);
        assert_eq!(scene.selected, [1, 3].into_iter().collect());
        assert_eq!(scene.highlighted, [1].into_iter().collect());
        assert_eq!(scene.presence, peers());
        assert_eq!(snapshot.items()[1].id, 2);
        assert_eq!(snapshot.bounds(), [-0.3, -0.3, 3.3, 0.3]);
    }

    #[test]
    fn capture_paints_active_and_idle_actor_badges() {
        let mut scene = Scene::default();
        scene.presence = peers();
        let bytes = crate::canvas::capture_png(&scene, ([0., 0.], 12.), 360, 240).unwrap();
        let rgb = image::load_from_memory(&bytes).unwrap().to_rgb8();
        for p in &scene.presence {
            let [r, g, b, _] = p.color_rgba().to_be_bytes();
            assert!(rgb.pixels().filter(|px| px.0 == [r, g, b]).count() > 40);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "isolated GPUI process only, with a temporary HOME"]
    fn incoming_deltas_during_human_drag() {
        use crate::canvas::{Viewport, XY, render};
        use crate::editors::tools::{Edit, Mods, Picker, Tools};
        use gpui::{
            AnyWindowHandle, AppContext, Application, Bounds, WindowBounds, WindowOptions, point,
            px, size,
        };
        struct Surface {
            view: Viewport,
            scene: Scene,
            tools: Tools,
        }
        impl gpui::Render for Surface {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                render(&self.view, &self.scene)
            }
        }
        struct Pick;
        impl Picker for Pick {
            fn hit(&mut self, at: XY) -> Option<u64> {
                (at == [0., 0.]).then_some(1)
            }
            fn within(&mut self, _: Rect, _: bool) -> Vec<u64> {
                unreachable!()
            }
            fn connects(&mut self, _: XY) -> bool {
                unreachable!()
            }
        }
        gpui::enable_headless_windows();
        Application::headless().run(|cx| {
            let mut view = Viewport::default();
            view.set_camera([0., 0.], 32.);
            let stats = view.clone();
            let mut scene = Scene::new((1..=2049).map(|id| pad(id, id as f64 - 1.)).collect());
            scene.presence = peers();
            let mut tools = Tools::default();
            tools.down(
                [0.; 2],
                [0.; 2],
                1,
                Mods {
                    ctrl: false,
                    shift: false,
                },
                &mut Pick,
            );
            tools.moved([-2., 3.], 0.1);
            assert!(tools.busy());
            scene.selected = tools.selection.iter().copied().collect();
            scene.overlay = tools.preview(scene.items(), 32., &|_| 0);
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(800.), px(600.)));
            let window = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| Surface { view, scene, tools }),
                )
                .unwrap();
            let draw = |cx: &mut gpui::App| {
                AnyWindowHandle::from(window)
                    .update(cx, |_, w, cx| {
                        w.refresh();
                        w.draw(cx).clear();
                    })
                    .unwrap();
            };
            let start = std::time::Instant::now();
            while !stats.frame_stats().complete {
                draw(cx);
                assert!(start.elapsed().as_secs() < 5);
            }
            let mut times = Vec::new();
            for n in 0..60 {
                let before = stats.frame_stats().frames;
                let start = std::time::Instant::now();
                window
                    .update(cx, |s, _, _| {
                        let agent = n % 2;
                        let x = 4. + agent as f64 * 4. + n as f64 / 100.;
                        s.scene.presence[agent].bounds = [x - 1., -1., x + 1., 1.];
                        s.scene.apply_delta(&[], vec![pad(5 + agent as u64, x)]);
                        assert!(s.tools.busy());
                        assert_eq!(s.scene.selection_bounds(), Some([-0.3, -0.3, 0.3, 0.3]));
                        assert_eq!(s.scene.overlay[0].bounds(), [-2.3, 2.7, -1.7, 3.3]);
                        assert_eq!(s.view.camera(), ([0.; 2], 32.));
                    })
                    .unwrap();
                draw(cx);
                times.push(start.elapsed());
                let frame = stats.frame_stats();
                assert_eq!(frame.frames, before + 1);
                assert!(frame.complete);
            }
            times.sort();
            eprintln!(
                "60 incremental headless GPUI draws, p50 {:?}, p95 {:?}, max {:?}",
                times[30], times[56], times[59]
            );
            window
                .update(cx, |s, w, _| {
                    assert_eq!(
                        s.tools.up([-2., 3.], &mut Pick),
                        [Edit::Move {
                            ids: vec![1],
                            delta: [-2., 3.]
                        }]
                    );
                    w.remove_window();
                })
                .unwrap();
            cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
        });
    }
}
