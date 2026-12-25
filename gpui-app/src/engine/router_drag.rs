//! Dragging a via that has to push its neighbours, or a stack of vias as one. Blood's router works
//! out what moves where, and writes it itself, from the same question.
use super::track_drag::{Dragged, Held};
use super::*;
use crate::editors::sexpr::{self, Sexpr};
use serde_json::json;
use std::collections::HashSet;

fn stack_members(board: &str) -> HashSet<(u64, u64)> {
    if board.contains("via_stack") { made_members(board, |kind| kind == "via_stack") } else { HashSet::new() }
}
/// The members of what is generated of the kinds that `wanted` picks.
fn made_members(board: &str, wanted: fn(&str) -> bool) -> HashSet<(u64, u64)> {
    let all = made_items(board).into_iter().filter(|n| n.get("type").is_some_and(|t| wanted(&t.arg(0))));
    all.flat_map(|n| n.get("members").into_iter().flat_map(|m| (1..m.items().len()).map(|i| m.arg(i - 1))).filter_map(|u| uuid_words(&u)).collect::<Vec<_>>()).collect()
}
/// What is generated on a board, from its text.
pub(super) fn made_items(board: &str) -> Vec<Sexpr> {
    let mut out = vec![];
    for (from, _) in board.match_indices("(generated") {
        let (mut depth, mut quoted, mut escaped) = (0, false, false);
        let end = board[from..].bytes().position(|c| {
            match c {
                _ if escaped => { escaped = false; return false }
                b'\\' if quoted => escaped = true,
                b'"' => quoted = !quoted,
                b'(' if !quoted => depth += 1,
                b')' if !quoted => depth -= 1,
                _ => {}
            }
            depth == 0
        });
        // Words in a text on the board may look like one.
        out.extend(end.and_then(|end| sexpr::parse(&board[from..=from + end]).ok()).filter(|n| n.key() == "generated"));
    }
    out
}

impl Doc {
    /// The vias and tracks of generated via stacks, which are made and replaced together. The
    /// engine does not list what is generated, so this reads the board's text.
    pub(super) fn stacked(&self) -> R<HashSet<(u64, u64)>> {
        let text = self.written_out()?;
        Ok(stack_members(&String::from_utf8_lossy(&text)))
    }
    /// All that belongs to something generated, as a length-tuning pattern.
    pub(super) fn generated(&self) -> R<HashSet<(u64, u64)>> {
        let text = self.written_out()?;
        Ok(made_members(&String::from_utf8_lossy(&text), |_| true))
    }
    /// Whether this via only moves with others: one of a generated stack, or one right above another.
    /// KiCad generates stacks of micro vias only. The board's text is not read for any other.
    pub(super) fn in_stack(&self, via: Raw, micro: bool) -> R<bool> {
        let net = self.text_at(via.net_off, via.net_len)?;
        for t in self.items.iter().filter(|t| t.kind == KB_ITEM_VIA && (t.at_x, t.at_y) == (via.at_x, via.at_y)) {
            if (t.uuid_hi, t.uuid_lo) != (via.uuid_hi, via.uuid_lo) && self.text_at(t.net_off, t.net_len)? == net {
                return Ok(true);
            }
        }
        Ok(micro && self.in_made_stack(via)?)
    }
    fn drag_question(&self, held: &Held, to: XY, shove: bool) -> R<Value> {
        let (project, dru) = self.rules.texts();
        Ok(json!({
            "base_seq": self.rev, "seed": held.seed(), "x": units(to[0])?, "y": units(to[1])?,
            "project": project, "dru": dru, "shove": shove, "stack": held.stack,
        }))
    }
    /// How a via lies with the cursor at `to`, and what it pushes. Not clear where the router finds no way.
    pub(super) fn router_lead(&mut self, held: &Held, to: XY, shove: bool) -> R<Dragged> {
        let mut out = Dragged { aim: to, to, routed: true, ..Dragged::default() };
        let question = self.drag_question(held, to, shove)?;
        let reply = match self.zone_read("route.drag.preview", &question) {
            Ok(reply) => reply,
            // How the router says that there is no way.
            Err(e) if e.contains(NO_WAY) => return Ok(out),
            Err(e) => return Err(e),
        };
        let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("Invalid Blood reply: {e}"))?;
        // It writes by itself and cannot tell a group about new pieces, so it leaves the group's tracks alone.
        let grouped = |u: &Value| u.as_str().and_then(uuid_words).and_then(|k| self.stable.get(&k)).is_some_and(|id| self.groups.contains_member(*id));
        if reply["removed"].as_array().is_some_and(|all| all.iter().any(grouped)) {
            return Ok(out);
        }
        let list = |k: &str| reply[k].as_array().ok_or(format!("Invalid Blood reply: no {k}"));
        for s in list("segments")? {
            let n = |k: &str| s[k].as_i64().ok_or("Invalid Blood reply: a track without a place");
            let layer = self.layers.iter().find(|l| l.copper && Some(l.id as i64) == s["layer"].as_i64()).ok_or("Unknown copper layer")?;
            out.runs.push((layer.name.clone(), mm(n("width")?), vec![xy(n("x1")?, n("y1")?), xy(n("x2")?, n("y2")?)]));
        }
        for v in list("vias")? {
            let at = v["x"].as_i64().zip(v["y"].as_i64()).ok_or("Invalid Blood reply: a via without a place")?;
            let id = v["uuid"].as_str().and_then(uuid_words).and_then(|k| self.stable.get(&k)).ok_or("Something moved meanwhile")?;
            let size = self.expression(self.get(*id)?)?.get("size").and_then(|s| s.num(0)).unwrap_or(0.);
            out.vias.push((xy(at.0, at.1), size));
        }
        out.clear = true;
        Ok(out)
    }
    /// Write what `router_lead` showed, as one step.
    pub(super) fn router_drag(&mut self, actor: &str, held: &Held, to: XY, shove: bool) -> R<()> {
        let mut question = self.drag_question(held, to, shove)?;
        let (label, mut tx) = ("Drag", 0);
        status("begin", unsafe { api().kb_tx_begin(self.h, actor.as_ptr(), actor.len(), label.as_ptr(), label.len(), &mut tx) })?;
        question["tx"] = json!(tx);
        // This commits by itself, so it is asked to have the teardrops follow.
        question["teardrops"] = json!(true);
        if let Err(e) = self.zone_read("route.drag.commit", &question) {
            unsafe { api().kb_tx_rollback(self.h, tx) };
            return Err(e);
        }
        self.refresh()
    }
}

#[cfg(test)]
#[path = "router_drag_tests.rs"]
mod tests;
