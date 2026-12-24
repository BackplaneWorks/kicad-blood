//! The person's steps, numbered over all files, so that several sheets have one order of undoing.
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static SAME: Cell<Option<u64>> = const { Cell::new(None) };
}

fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Whatever `change` does to any number of files is one step.
pub fn together<T>(change: impl FnOnce() -> T) -> T {
    struct Before(Option<u64>);
    impl Drop for Before {
        fn drop(&mut self) {
            SAME.set(self.0);
        }
    }
    let before = SAME.get();
    let _end = Before(before);
    SAME.set(before.or_else(|| Some(next())));
    change()
}

/// Those of one file.
#[derive(Debug, Default)]
pub struct Steps {
    done: Vec<u64>,
    /// Taken back: the step, and when.
    undone: Vec<(u64, u64)>,
    /// When the last new one was made.
    edited: u64,
    // Only Page Settings restores the visible sheet on undo and redo.
    pages: std::collections::HashMap<u64, String>,
}

impl super::Document {
    pub(crate) fn mark_page_change(&mut self, instance: String) {
        if let Some(step) = self.steps.last() {
            self.steps.pages.insert(step, instance);
        }
    }
}

impl Steps {
    pub(crate) fn page_instance(&self, step: u64) -> Option<&str> {
        self.pages.get(&step).map(String::as_str)
    }

    pub(super) fn edit(&mut self) {
        self.edited = SAME.get().unwrap_or_else(next);
        self.done.push(self.edited);
        self.clear_redo();
    }
    pub(super) fn clear_redo(&mut self) {
        for (step, _) in self.undone.drain(..) {
            self.pages.remove(&step);
        }
    }
    pub(super) fn undo(&mut self) {
        if let Some(step) = self.done.pop() {
            self.undone.push((step, next()));
        }
    }
    pub(super) fn redo(&mut self) {
        if let Some((step, _)) = self.undone.pop() {
            self.done.push(step);
        }
    }
    /// The step taken back last never was: the change it belonged to was refused.
    pub(super) fn forget(&mut self) {
        if let Some((step, _)) = self.undone.pop() {
            self.pages.remove(&step);
        }
    }
    /// The step to undo next.
    pub fn last(&self) -> Option<u64> {
        self.done.last().copied()
    }
    /// The step to redo next, unless something new was done after it was taken back.
    pub fn next(&self, edited: u64) -> Option<u64> {
        self.undone.last().filter(|u| u.1 > edited).map(|u| u.0)
    }
    /// The step that undo or redo would take in this file alone.
    pub fn at(&self, redo: bool) -> Option<u64> {
        if redo { self.next(0) } else { self.last() }
    }
    pub fn edited(&self) -> u64 {
        self.edited
    }
}

/// The step to undo, or to redo, of these files as a whole.
pub fn due<'a>(files: impl Iterator<Item = &'a Steps> + Clone, redo: bool) -> Option<u64> {
    if !redo {
        return files.filter_map(Steps::last).max();
    }
    let edited = files.clone().map(Steps::edited).max()?;
    files.filter_map(|s| s.next(edited)).min()
}

#[cfg(test)]
mod tests {
    use super::{Steps, due, together};

    #[test]
    fn files_have_one_order() {
        let (mut a, mut b) = (Steps::default(), Steps::default());
        a.edit();
        together(|| {
            a.edit();
            b.edit();
        });
        b.edit();
        let at = |a: &Steps, b: &Steps, redo| due([a, b].into_iter(), redo);
        // The last one is on b alone, the one before on both.
        assert!(at(&a, &b, false) == b.last() && a.last() < b.last());
        b.undo();
        assert!(at(&a, &b, false) == a.last() && a.last() == b.last());
        let both = a.last();
        a.undo();
        b.undo();
        assert_eq!(at(&a, &b, true), both);
        assert!(at(&a, &b, false) == a.last() && b.last().is_none());
        a.redo();
        b.redo();
        assert!(at(&a, &b, true).is_some_and(|s| Some(s) > both));
        // Something new on a: what was taken back on b is gone.
        a.edit();
        assert_eq!(at(&a, &b, true), None);
        a.undo();
        assert_eq!(at(&a, &b, true), a.next(0));
    }
}

#[test]
fn page_target_survives_redo_but_not_branching() {
    let mut s = Steps::default();
    s.edit();
    let first = s.last().unwrap();
    s.pages.insert(first, "/copy4".into());
    s.undo();
    assert_eq!(s.page_instance(s.at(true).unwrap()), Some("/copy4"));
    s.redo();
    assert_eq!(s.page_instance(s.last().unwrap()), Some("/copy4"));
    s.undo();
    s.edit();
    assert_eq!(s.page_instance(first), None);
    assert_eq!(s.page_instance(s.last().unwrap()), None);
}
