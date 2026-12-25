//! Editing Options: how `R` and `F` work on a board, and what a click on a sheet starts.
use super::*;
use crate::editors::{editing::{self, Editing}, tools::Mirror};

const STEP: &str = "R turns by, in degrees";
const FLIP: &str = "F turns over";
const ACROSS: &str = "left to right";
const DOWN: &str = "top to bottom";
const STARTS: &str = "Start a wire by a click on a free end";

impl Form {
    pub(super) fn lay_out_options(&mut self, now: Editing) {
        self.head("On a board");
        self.text(STEP, &now.step.to_string());
        self.one(FLIP, ACROSS, [DOWN.to_owned()]);
        if let (Mirror::Vertical, Some(Field { value: Value::One(_, at), .. })) = (now.flip, self.fields.last_mut()) {
            *at = 1;
        }
        self.head("On a schematic");
        self.tick(STARTS, now.start_wires);
        self.active = 1;
    }
    pub(super) fn options(&self) -> Result<Editing, String> {
        let flip = if self.chosen(FLIP).is_some() { Mirror::Vertical } else { Mirror::Horizontal };
        Ok(Editing { step: editing::step(self.typed(STEP)?)?, flip, start_wires: self.is(STARTS) })
    }
    pub(super) fn options_said(&self) -> Result<String, String> {
        let o = self.options()?;
        Ok(format!("R goes to the next multiple of {}°, F turns over {}", o.step, if o.flip == Mirror::Vertical { DOWN } else { ACROSS }))
    }
}
impl KicadBloodPane {
    pub(super) fn open_options(&mut self) -> Result<(), String> {
        let mut form = Form::new(Kind::Options, PathBuf::new(), 0);
        form.lay_out_options(self.editing);
        form.settle();
        self.bulk = Some(form);
        Ok(())
    }
    /// They hold from now on, also when they cannot be written down.
    pub(super) fn keep_options(&mut self) -> Result<(), String> {
        let Some(form) = &self.bulk else { return Ok(()) };
        let (new, said) = (form.options()?, form.options_said()?);
        self.editing = new;
        self.message = Some(match new.remember() {
            Ok(()) => said,
            Err(why) => format!("{said}, for now only: {why}"),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, set};
    use super::*;
    use core::prelude::v1::test;
    #[test]
    fn the_form_shows_what_is_set_and_says_what_will_be() {
        let of = |now| {
            let mut f = blank(Kind::Options);
            f.lay_out_options(now);
            f
        };
        for now in [Editing::default(), Editing { step: 22.5, flip: Mirror::Vertical, start_wires: false }] {
            assert_eq!(of(now).options(), Ok(now));
        }
        let mut f = of(Editing::default());
        set(&mut f, STEP, "45");
        set(&mut f, FLIP, DOWN);
        f.settle();
        assert_eq!(f.outcome().unwrap(), "R goes to the next multiple of 45°, F turns over top to bottom");
        set(&mut f, STEP, "0");
        f.settle();
        assert!(f.outcome().is_err() && f.options().is_err());
    }
}
