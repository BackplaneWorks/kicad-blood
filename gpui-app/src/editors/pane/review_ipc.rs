//! A snapshot takes a cheap scene clone and never moves the person's camera.
//! Resolve against the open Document, including edits that have not been saved.
use super::*;
use crate::ipc::review::{self, Snapshot};
use crate::review_focus::ReviewFocus;

/// The banner covers the top of the canvas.
fn under_banner([x, y, r, b]: Rect) -> Rect {
    [x, y - (b - y) * 0.1, r, b]
}

impl Sheet {
    pub(super) fn set_review_focus(&mut self, focus: ReviewFocus) -> Result<(), String> {
        let resolved = self.doc.review(&focus)?;
        if focus.zoom
            && let Some(bounds) = resolved.bounds
        {
            self.view.fit(under_banner(bounds));
        }
        self.scene.review = Some(Arc::new(resolved));
        self.review_focus = Some(focus);
        Ok(())
    }

    pub(super) fn clear_review_focus(&mut self) {
        self.review_focus = None;
        self.scene.review = None;
    }

    pub(super) fn refresh_review_focus(&mut self) -> Result<(), String> {
        if let Some(focus) = &self.review_focus {
            // Old scene indices no longer identify the same objects. Never
            // repaint a stale mapping if this edit made resolution fail.
            self.scene.review = None;
            self.scene.review = Some(Arc::new(self.doc.review(focus)?));
        }
        Ok(())
    }

    fn review_info(&self, scene: &Scene) -> Value {
        let mut info = json!({"ok":true, "doc_id":self.doc.path(), "seq":self.shown,
            "active":scene.review.is_some(),"missing":[],"revision":self.focus_revision,
            "matched_refs":[],"matched_nets":[],"airwires":0,"bbox_mm":scene.bounds()});
        if let Some(view) = &scene.review {
            info["matched_nets"] = json!(view.nets.iter().map(|n| &n.name).collect::<Vec<_>>());
            info["matched_refs"] = json!(view.parts);
            info["airwires"] = json!(view.nets.iter().map(|n| n.unrouted).sum::<usize>());
            info["bbox_mm"] = json!(view.bounds.unwrap_or_else(|| scene.bounds()));
            info["bounds_mm"] = json!(view.bounds);
            info["missing"] = json!(view.missing);
            info["refs"] = json!(view.parts);
            info["nets"] =
                json!(view.nets.iter().map(|n| json!({
                "name":n.name,"color":format!("#{:06x}",n.color >> 8),"unrouted":n.unrouted
            })).collect::<Vec<_>>());
            info["callouts"] = json!(
                view.callouts
                    .iter()
                    .map(|c| json!({
                        "number":c.number, "at_mm":c.at, "label":c.label
                    }))
                    .collect::<Vec<_>>()
            );
        }
        info
    }
}

fn parse_focus(spec: &Value) -> Result<ReviewFocus, String> {
    let mut value = spec.clone();
    for key in ["nets", "refs", "footprints", "symbols"] {
        if let Some(v) = value.get_mut(key)
            && v.is_string()
        {
            *v = json!(
                v.as_str()
                    .unwrap()
                    .split(',')
                    .map(str::trim)
                    .collect::<Vec<_>>()
            );
        }
    }
    // KiCad v2 uses {kind, target}, while the embedded editor also accepts
    // {ref} and {net}. Keep the original spec intact for GetReviewFocus.
    if let Some(notes) = value.get_mut("callouts").and_then(Value::as_array_mut) {
        for note in notes {
            let key = match note["kind"].as_str() {
                Some("ref") => "ref",
                Some("net") => "net",
                _ => continue,
            };
            if note.get(key).is_none() {
                note[key] = note["target"].clone();
            }
        }
    }
    if let Some(drc) = value.get("drc").and_then(Value::as_bool) {
        value["markers"] = drc.into();
    }
    let mut f: ReviewFocus = serde_json::from_value(value).map_err(|e| e.to_string())?;
    for (key, field) in [("callout_ref", "ref"), ("callout_net", "net")] {
        for entry in spec[key].as_array().into_iter().flatten() {
            let (anchor, label) = entry
                .as_str()
                .and_then(|s| s.split_once(','))
                .ok_or("Expected anchor,label")?;
            f.callouts.push(
                serde_json::from_value(json!({(field):anchor,"label":label}))
                    .map_err(|e| e.to_string())?,
            );
        }
    }
    if !(0.0..=1.0).contains(&f.dim_others) || !(0.0..=1e6).contains(&f.margin_mm) {
        return Err("Invalid dim_others or margin_mm".into());
    }
    Ok(f)
}

impl Sheet {
    pub(super) fn receive_focus(&mut self) -> Result<(), String> {
        if let Some(state) = agents::take_review(self.doc.path()) {
            self.focus_revision = state["revision"].as_u64().unwrap_or_default();
            if state["spec"].is_null() {
                self.clear_review_focus();
            } else {
                self.set_review_focus(parse_focus(&state["spec"])?)?;
            }
        }
        Ok(())
    }
}

impl KicadBloodPane {
    /// The banner says what the canvas shows, whoever changed it.
    pub(super) fn show_review(&mut self) {
        let review = self.sheets.get(&self.mode()).and_then(|s| s.scene.review.clone());
        if self.reviewed.as_ref().map(Arc::as_ptr) == review.as_ref().map(Arc::as_ptr) {
            return;
        }
        let banner = &mut self.ui.review_banner;
        if let Some(r) = &review {
            let notes = r.callouts.iter().map(|c| ui::ReviewBannerCallout {
                id: c.number as u64,
                label: c.label.clone(),
                anchor: None,
                x_mm: c.at[0],
                y_mm: c.at[1],
                color_rgb: 0xf2c14e,
            });
            let old = (banner.callouts_expanded, banner.selected_callout);
            let same = self.reviewed.as_ref().is_some_and(|o| o.callouts == r.callouts);
            let nets = r.nets.iter().map(|n| (n.name.clone(), n.color >> 8)).collect();
            banner.set_from_resolved(r.title.clone(), nets, r.parts.clone(), notes.collect(), r.missing.clone(), r.dim);
            for (pill, net) in banner.nets.iter_mut().zip(&r.nets) {
                (pill.visible, pill.unrouted) = (!net.hidden, net.unrouted);
            }
            // What still needs routing is never among the "+12 nets".
            banner.nets.sort_by_key(|n| n.unrouted == 0);
            if same {
                (banner.callouts_expanded, banner.selected_callout) = old;
            }
        } else {
            banner.clear();
        }
        self.reviewed = review;
    }

    /// Whether Esc has nothing else left to end.
    pub(super) fn review_is_last(&self) -> bool {
        self.sheets.get(&self.mode()).is_some_and(|s| {
            s.scene.review.is_some() && !s.tools.busy() && s.tools.mode() == &Mode::Select && s.tools.selection.is_empty()
        })
    }

    pub(super) fn review_action(&mut self, action: UiAction, cx: &mut Context<Self>) {
        if action == UiAction::ClearReviewFocus {
            return self.dismiss_review(cx);
        }
        self.show_review();
        self.ui.apply_local(&action);
        let dim = self.ui.review_banner.dim_others;
        let Some(sheet) = self.sheets.get_mut(&self.ui.toolbar.mode) else { return };
        let (Some(focus), Some(shown)) = (&mut sheet.review_focus, &mut sheet.scene.review) else { return };
        match action {
            UiAction::ZoomToReviewFocus => {
                if let Some(bounds) = shown.bounds {
                    sheet.view.fit(under_banner(bounds));
                }
            }
            UiAction::CycleReviewDim => {
                focus.dim_others = dim;
                Arc::make_mut(shown).dim = dim;
            }
            UiAction::FocusReviewCallout { x_mm, y_mm, .. } => {
                let scale = sheet.view.px_per_mm().max(20.);
                sheet.view.set_camera([x_mm, y_mm], scale);
            }
            UiAction::ToggleReviewNet(name) => {
                match focus.hidden.iter().position(|n| *n == name) {
                    Some(at) => drop(focus.hidden.remove(at)),
                    None => focus.hidden.push(name),
                }
                if let Err(e) = sheet.refresh_review_focus() {
                    self.message = Some(e);
                }
            }
            _ => {}
        }
    }

    /// Esc dismisses the local view immediately. A racing agent's newer
    /// focus must survive the round trip to the engine.
    pub(super) fn dismiss_review(&mut self, cx: &mut Context<Self>) {
        let Ok(sheet) = self.sheet() else { return };
        sheet.clear_review_focus();
        let revision = sheet.focus_revision;
        if revision == 0 {
            return;
        }
        let path = sheet.doc.path().to_owned();
        cx.background_executor()
            .spawn(async move {
                let doc_id = agents::canonical_path(&path)
                    .unwrap_or_else(|_| agents::strip_verbatim_prefix(path));
                let params = json!({"doc_id": doc_id, "if_revision": revision});
                if let Err(e) = agents::review_state(review::CLEAR, "editor", params) {
                    log::warn!("Cannot clear review in engine: {e}");
                }
            })
            .detach();
    }

    pub(super) fn review_request(
        &mut self,
        cmd: &'static str,
        params: Value,
        request: IpcEnvelope,
        cx: &mut Context<Self>,
    ) {
        let mut params = if params.is_null() { json!({}) } else { params };
        let target = || -> Result<_, String> {
            if !params.is_object() {
                return Err("Expected a JSON object".into());
            }
            let doc_id = params
                .get("doc_id")
                .map(|id| id.as_str().ok_or("Expected a string doc_id"))
                .transpose()?
                .filter(|id| !id.is_empty());
            let mode = self.target(request.document.as_deref().or(doc_id), false)?;
            if let Some(id) = doc_id
                && self.target(Some(id), false)? != mode
            {
                return Err("Conflicting document and doc_id".into());
            }
            Ok(mode)
        };
        let mode = match target() {
            Ok(m) => m,
            Err(e) => return request.reply_err(e),
        };
        let Some(sheet) = self.sheets.get_mut(&mode) else {
            return request.reply_err("Document closed");
        };
        // Fast local diagnostic for screenshot tools. Polling the full review state
        // refreshes the pane and would itself generate the frames being measured.
        if cmd == review::GET && params.get("frame_stats_only") == Some(&Value::Bool(true)) {
            let frame = sheet.view.frame_stats();
            return request.reply_ok(json!({
                "presented": frame.presented_frame,
                "complete": frame.complete && frame.presented_frame == frame.frames && frame.frames > 0,
                "interval_ms": frame.present_interval.map(|dt| dt.as_secs_f64() * 1000.),
                "paint_ms": frame.paint_time.as_secs_f64() * 1000.,
                "items": frame.items,
            }));
        }
        if cmd == review::RENDER {
            let fmt = params
                .get("format")
                .or_else(|| params["spec"].get("format"));
            match fmt.and_then(Value::as_str).unwrap_or("png") {
                "png" => return sheet.render_review(params, request, cx),
                "svg" => {}
                _ => return request.reply_err("Expected png or svg"),
            }
        }
        if cmd == review::SET
            && let Err(e) = parse_focus(params.get("spec").unwrap_or(&params))
        {
            return request.reply_err(e);
        }
        let path = sheet.doc.path().to_owned();
        let doc_id = agents::canonical_path(&path)
            .unwrap_or_else(|_| agents::strip_verbatim_prefix(path.clone()));
        params["doc_id"] = json!(doc_id);
        let actor = request.actor.clone().unwrap_or_else(|| "agent".into());
        let task = cx
            .background_executor()
            .spawn(async move { agents::review_state(cmd, &actor, params) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let updated = result.and_then(|mut state| {
                    let sheet = this
                        .sheets
                        .get_mut(&mode)
                        .filter(|s| s.doc.path() == path)
                        .ok_or("Document closed during review")?;
                    sheet.catch_up()?;
                    if cmd == review::RENDER {
                        return Ok(state);
                    }
                    let info = sheet.review_info(&sheet.scene);
                    for (key, value) in info.as_object().unwrap() {
                        if state.get(key).is_none() {
                            state[key] = value.clone();
                        }
                    }
                    Ok(state)
                });
                match updated {
                    Ok(state) => request.reply_ok(state),
                    Err(e) => request.reply_err(e),
                }
                this.sync();
                cx.notify();
            });
        })
        .detach();
    }
}

impl Sheet {
    fn render_review(
        &mut self,
        params: Value,
        request: IpcEnvelope,
        cx: &mut Context<KicadBloodPane>,
    ) {
        let mut prepare = || -> Result<_, String> {
            self.catch_up()?;
            let mut options = params.clone();
            if let Some(spec) = params.get("spec") {
                for (k, v) in spec.as_object().ok_or("Expected review spec object")? {
                    if k != "out_path" {
                        options[k] = v.clone();
                    }
                }
            }
            let options = Snapshot::parse(&options)?;
            let mut scene = self.scene.clone();
            let specified = [
                "nets",
                "refs",
                "symbols",
                "footprints",
                "callouts",
                "callout_ref",
                "callout_net",
                "spec",
            ]
            .iter()
            .any(|k| params.get(k).is_some());
            let zoom = if specified {
                let f = parse_focus(params.get("spec").unwrap_or(&params))?;
                scene.review = Some(Arc::new(self.doc.review(&f)?));
                f.zoom
            } else {
                params.get("zoom").and_then(Value::as_bool).unwrap_or(true)
            };
            let camera = if zoom {
                let mut view = Viewport::default();
                view.measure([0., 0., options.width as f64, options.height as f64]);
                view.fit(
                    scene
                        .review
                        .as_ref()
                        .and_then(|r| r.bounds)
                        .unwrap_or_else(|| scene.bounds()),
                );
                view.camera()
            } else {
                self.view.camera()
            };
            let info = self.review_info(&scene);
            Ok((scene, camera, options, info))
        };
        let (scene, camera, options, info) = match prepare() {
            Ok(done) => done,
            Err(e) => return request.reply_err(e),
        };
        cx.background_executor()
            .spawn(async move {
                let result = canvas::capture_png(&scene, camera, options.width, options.height)
                    .and_then(|png| options.deliver(&png, info));
                match result {
                    Ok(info) => request.reply_ok(info),
                    Err(e) => request.reply_err(e),
                }
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::parse_focus;
    use serde_json::json;
    #[test]
    fn v2_and_embedded_callouts_resolve_to_the_same_anchors() {
        let native = parse_focus(&json!({"nets":"USB+, USB-","refs":"U1,U2","callouts":[
            {"kind":"ref","target":"U1","label":"Part"},
            {"kind":"net","target":"USB+","label":"Track"},
            {"kind":"xy","x_mm":1.5,"y_mm":2.5,"label":"XY"}
        ]}))
        .unwrap();
        let embedded = parse_focus(
            &json!({"nets":["USB+","USB-"],"refs":["U1","U2"],"callouts":[
                {"ref":"U1","label":"Part"},{"net":"USB+","label":"Track"},
                {"x":1.5,"y":2.5,"label":"XY"}
            ]}),
        )
        .unwrap();
        assert_eq!(native, embedded);
    }
}
