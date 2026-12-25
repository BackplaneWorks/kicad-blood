//! Microvia stacks for the person: placing one, making one of what is selected, one at the end of a
//! track, and the form that changes one.
use super::*;
use crate::editors::via_stacks::{FARTHEST, Stack};
use crate::engine::via_stacks::Placed;

const FROM: &str = "From layer";
const TO: &str = "To layer";
const LIE: &str = "The vias are";
const SIZES: &str = "Size and hole";
const SIZE: &str = "Via size";
const DRILL: &str = "Via hole";
const PITCH: &str = "Distance between vias";
const FILLED: &str = "Fill the holes";
const CAPPED: &str = "Cap the outside via";

#[derive(Default)]
pub(super) struct Stacks {
    /// The one that is changed. Without, the form is for one to be placed.
    was: Option<Placed>,
    ids: Vec<u64>,
    stack: Stack,
}

/// With its vias `pitch` apart, each in the direction it was in.
fn spaced(stack: &Stack, pitch: f64) -> Vec<XY> {
    let mut out: Vec<XY> = stack.hops.first().copied().into_iter().collect();
    for w in stack.hops.windows(2) {
        let next = Stack { staggered: true, pitch, hops: out.clone(), ..Stack::default() }.onward([out[out.len() - 1][0] + w[1][0] - w[0][0], out[out.len() - 1][1] + w[1][1] - w[0][1]], true);
        out.push(next);
    }
    out
}

impl Form {
    fn lay_out_stack(&mut self, copper: &[String]) {
        let s = self.stacks.stack.clone();
        let pick = |form: &mut Self, name: &str, all: Vec<String>, now: usize| {
            form.one(name, &all[0], all[1..].iter().cloned());
            if let Some(Field { value: Value::One(_, at), .. }) = form.fields.last_mut() {
                *at = now;
            }
        };
        self.head(if s.preset.is_empty() { "Microvia stack" } else { &s.preset });
        for (name, end) in [(FROM, &s.ends[0]), (TO, &s.ends[1])] {
            pick(self, name, copper.to_vec(), copper.iter().position(|l| l == end).unwrap_or(0));
        }
        pick(self, LIE, ["above one another", "beside one another"].map(String::from).to_vec(), usize::from(s.staggered));
        let pitch = if s.pitch > 0. { s.pitch } else { s.size * 2. };
        self.text(PITCH, format!("{} mm", (pitch * 1e6).round() / 1e6));
        self.when(LIE, 1);
        self.tick(FILLED, s.filled);
        self.when(LIE, 1);
        self.tick(CAPPED, s.capped);
        pick(self, SIZES, ["as typed here", "those of the net's class"].map(String::from).to_vec(), usize::from(s.by_class));
        for (name, v) in [(SIZE, s.size), (DRILL, s.drill)] {
            self.text(name, format!("{v} mm"));
            self.when(SIZES, 0);
        }
        self.active = self.fields.iter().position(|f| f.name == SIZE).unwrap_or(1);
    }
    /// The stack that the form asks for.
    fn stack_asked(&self) -> Result<Stack, String> {
        let word = |name: &str| self.fields.iter().find_map(|f| match &f.value {
            Value::One(all, i) if f.name == name => Some(all[*i].clone()),
            _ => None,
        }).unwrap_or_default();
        let was = &self.stacks.stack;
        let mut new = Stack { ends: [word(FROM), word(TO)], staggered: self.index(LIE) == 1, by_class: self.index(SIZES) == 1, capped: self.is(CAPPED), ..was.clone() };
        if !new.by_class {
            (new.size, new.drill) = (self.long(SIZE)?, self.long(DRILL)?);
        }
        if new.staggered {
            new.pitch = self.long(PITCH)?;
            new.filled = self.is(FILLED);
            if new.pitch > 0. && new.pitch <= FARTHEST && (new.pitch - was.pitch).abs() > 1e-9 {
                new.hops = spaced(was, new.pitch);
            }
        } else {
            new.hops.truncate(1);
            new.filled = true;
        }
        new.check()?;
        Ok(new)
    }
    pub(super) fn stack_edit(&self) -> Result<(Edit, String), String> {
        let stack = self.stack_asked()?;
        let Some(was) = &self.stacks.was else {
            return Ok((Edit::Stack { stack, net: String::new(), was: None, ids: vec![] }, "Click on the board to place it".into()));
        };
        if stack == was.stack {
            return Err("Nothing to change yet".into());
        }
        let said = format!("Changes the stack from {} to {}", stack.ends[0], stack.ends[1]);
        Ok((Edit::Stack { stack, net: was.net.clone(), was: Some(was.uuid.clone()), ids: self.stacks.ids.clone() }, said))
    }
    /// The stack to place, when the form is for one that is not there yet.
    pub(super) fn stack_to_place(&self) -> Option<Result<Stack, String>> {
        (self.kind == Kind::Stack && self.stacks.was.is_none()).then(|| self.stack_asked())
    }
}

impl KicadBloodPane {
    fn board_presets(&mut self) -> Result<Vec<Stack>, String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        Ok(Stack::presets(self.sheet()?.doc.path()))
    }
    pub(in super::super) fn stack_names(&mut self) -> Vec<String> {
        self.board_presets().unwrap_or_default().into_iter().map(|s| s.preset).collect()
    }
    /// Take the stack tool in hand: with the only preset, one that is asked for, or one from the form.
    pub(in super::super) fn place_stack(&mut self) -> Result<(), String> {
        let mut presets = self.board_presets()?;
        if self.sheet()?.tools.busy() {
            return Err("Finish or cancel the drawing first".into());
        }
        match presets.len() {
            0 => self.open_stack(None, vec![]),
            1 => self.stack_in_hand(presets.remove(0)),
            _ => {
                self.ask(Ask::Stack { routed: None }, self.stack_kept.clone());
                Ok(())
            }
        }
    }
    pub(super) fn stack_in_hand(&mut self, stack: Stack) -> Result<(), String> {
        self.stack_kept = stack.preset.clone();
        let (staggered, sheet) = (stack.staggered, self.sheet()?);
        sheet.tools.set_mode(Mode::Stack(Box::new(stack)));
        self.message = Some(if staggered { "Click where the first via goes, then once for each of the others. Ctrl for any direction" } else { "Click where the stack goes" }.into());
        Ok(())
    }
    /// `Ctrl+Shift+V` while a track is drawn.
    pub(in super::super) fn stack_at_end(&mut self) -> Result<(), String> {
        let presets = self.board_presets()?;
        let sheet = self.sheet()?;
        if !sheet.tools.routing() {
            return Err("Draw a track first. The stack comes at its end".into());
        }
        let (raw, at) = (sheet.view.cursor.unwrap_or_default(), sheet.tools.spot());
        let now = sheet.tools.leg_layer().to_owned();
        if presets.is_empty() {
            return Err("There are no microvia stacks to choose from. Add one in Board Setup, Microvia Stacks".into());
        }
        // The one chosen last, or the only one that starts or ends here.
        let here: Vec<&Stack> = presets.iter().filter(|s| s.ends.contains(&now)).collect();
        let chosen = here.iter().find(|s| s.preset == self.stack_kept).or(here.first().filter(|_| here.len() == 1));
        match (chosen, here.len()) {
            (Some(stack), _) => self.stack_through((*stack).clone(), raw, at),
            (None, 0) => Err(format!("The track is on {now}. No microvia stack in Board Setup starts or ends there")),
            _ => {
                self.ask(Ask::Stack { routed: Some((raw, at)) }, "");
                Ok(())
            }
        }
    }
    fn stack_through(&mut self, stack: Stack, raw: XY, at: XY) -> Result<(), String> {
        self.stack_kept = stack.preset.clone();
        let (sheet, filter) = self.picked()?;
        sheet.tools.point(at);
        let (tools, mut pick) = sheet.picking(filter);
        let edits = tools.stack_through(stack, raw, &mut pick);
        let error = pick.error.take();
        self.commit(edits);
        error.map_or(Ok(()), Err)
    }
    pub(in super::super) fn stack_answer(&mut self, routed: Option<(XY, XY)>, name: &str) -> Result<(), String> {
        let stack = self.board_presets()?.into_iter().find(|s| s.preset.eq_ignore_ascii_case(name)).ok_or_else(|| format!("Board Setup has no microvia stack {name}"))?;
        match routed {
            Some((raw, at)) => self.stack_through(stack, raw, at),
            None => self.stack_in_hand(stack),
        }
    }
    /// The selected micro vias and the tracks between them become a stack.
    pub(in super::super) fn stack_from(&mut self) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let ids: Vec<u64> = self.sheet()?.tools.selection.iter().copied().collect();
        if ids.is_empty() {
            return Err("Select the micro vias first, with the tracks between them".into());
        }
        self.apply(&[Edit::StackFrom { ids }])?;
        self.message = Some("They are a microvia stack now".into());
        Ok(())
    }
    /// The form of the stack that is selected. False when there is none.
    pub(super) fn open_stack_at(&mut self) -> Result<bool, String> {
        let sheet = self.sheet()?;
        let ids: Vec<u64> = sheet.tools.selection.iter().copied().collect();
        let Some(placed) = sheet.doc.stack_at(&ids)? else { return Ok(false) };
        if sheet.doc.whole_stacks(&ids[..1])?.len() != ids.len() {
            return Ok(false);
        }
        self.open_stack(Some(placed), ids)?;
        Ok(true)
    }
    pub(super) fn open_stack(&mut self, was: Option<Placed>, ids: Vec<u64>) -> Result<(), String> {
        if self.mode() != EditorMode::Pcb {
            return Err("This works on a board".into());
        }
        let sheet = self.sheet()?;
        let copper = sheet.copper();
        if copper.len() < 2 {
            return Err("A microvia stack needs two copper layers or more".into());
        }
        let stack = match &was {
            Some(placed) => placed.stack.clone(),
            None => {
                let (size, drill) = sheet.tools.rules.micro;
                Stack { ends: [copper[0].clone(), copper[2.min(copper.len() - 1)].clone()], ..Stack::default() }.sized(size, drill)
            }
        };
        let mut form = Form { stacks: Stacks { was, ids, stack }, ..Form::new(Kind::Stack, sheet.doc.path().to_owned(), sheet.doc.revision()) };
        form.lay_out_stack(&copper);
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn the_form_changes_a_stack() {
        let copper = ["F.Cu", "In1.Cu", "In2.Cu", "In3.Cu", "B.Cu"].map(String::from);
        let stack = Stack { ends: [copper[0].clone(), copper[2].clone()], size: 0.3, drill: 0.1, staggered: true, pitch: 0.5, hops: vec![[1., 1.], [1., 1.5]], ..Stack::default() };
        let was = Placed { uuid: "u".into(), stack: stack.clone(), net: "A".into(), locked: false };
        let mut form = Form { stacks: Stacks { was: Some(was), ids: vec![1, 2, 3], stack: stack.clone() }, ..blank(Kind::Stack) };
        form.lay_out_stack(&copper);
        assert_eq!(form.stack_edit().unwrap_err(), "Nothing to change yet");
        assert!(form.stack_to_place().is_none());
        set(&mut form, PITCH, "0.7");
        set(&mut form, TO, "In3.Cu");
        let (Edit::Stack { stack: new, net, was: Some(was), ids }, _) = form.stack_edit().unwrap() else { panic!() };
        assert_eq!((net.as_str(), was.as_str(), ids.len()), ("A", "u", 3));
        assert_eq!((new.hops.clone(), new.hop(2)), (vec![[1., 1.], [1., 1.7]], [1., 2.4]));
        assert_eq!(new.ends[1], "In3.Cu");
        set(&mut form, PITCH, "30");
        assert!(form.stack_edit().is_err());
        set(&mut form, LIE, "above one another");
        let (Edit::Stack { stack: new, .. }, _) = form.stack_edit().unwrap() else { panic!() };
        assert!(!new.staggered && new.filled && new.hops.len() == 1);
        set(&mut form, SIZES, "those of the net's class");
        set(&mut form, TO, "F.Cu");
        assert!(form.stack_edit().is_err());
        // For one to be placed there is nothing to compare with.
        form.stacks.was = None;
        set(&mut form, TO, "B.Cu");
        assert!(form.stack_to_place().unwrap().unwrap().by_class);
    }
}
