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

#[derive(Debug)]
struct Entry {
    // Shared by all files in one user action.
    step: u64,
    // Current group identity in this document's Blood history.
    revision: u64,
    // Global order in which the entry reached its current stack.
    order: u64,
}

/// Those of one file.
#[derive(Debug, Default)]
pub struct Steps {
    done: Vec<Entry>,
    /// Taken back: the step, and when.
    undone: Vec<Entry>,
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

    pub(super) fn edit(&mut self, revision: u64) {
        self.edited = SAME.get().unwrap_or_else(next);
        self.done.push(Entry {
            step: self.edited,
            revision,
            order: self.edited,
        });
        self.clear_redo();
    }

    pub(super) fn clear_redo(&mut self) {
        for entry in self.undone.drain(..) {
            self.pages.remove(&entry.step);
        }
    }

    /// Agent replay can take a dependent personal edit from the middle of
    /// either stack. Never substitute a newer unrelated step for a missing one.
    pub(super) fn replay(&mut self, redo: bool, previous: u64, revision: u64) {
        let (from, to) = if redo {
            (&mut self.undone, &mut self.done)
        } else {
            (&mut self.done, &mut self.undone)
        };
        let Some(i) = from
            .iter()
            .rposition(|e| previous == 0 || e.revision == previous)
        else {
            return;
        };
        let entry = from.remove(i);
        to.push(Entry {
            step: entry.step,
            revision,
            order: next(),
        });
    }
    /// The step taken back last never was: the change it belonged to was refused.
    pub(super) fn forget(&mut self) {
        if let Some(entry) = self.undone.pop() {
            self.pages.remove(&entry.step);
        }
    }
    /// The step to undo next.
    pub fn last(&self) -> Option<u64> {
        self.done.last().map(|e| e.step)
    }
    /// The step to redo next, unless something new was done after it was taken back.
    pub fn next(&self, edited: u64) -> Option<u64> {
        self.undone
            .last()
            .filter(|u| u.order > edited)
            .map(|u| u.step)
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
        return files
            .filter_map(|s| s.done.last())
            .max_by_key(|e| e.order)
            .map(|e| e.step);
    }
    let edited = files.clone().map(Steps::edited).max()?;
    files
        .filter_map(|s| s.undone.last())
        .filter(|e| e.order > edited)
        .max_by_key(|e| e.order)
        .map(|e| e.step)
}

#[cfg(test)]
mod tests {
    use super::{Steps, due, together};

    #[test]
    fn files_have_one_order() {
        let (mut a, mut b) = (Steps::default(), Steps::default());
        a.edit(0);
        together(|| {
            a.edit(0);
            b.edit(0);
        });
        b.edit(0);
        let at = |a: &Steps, b: &Steps, redo| due([a, b].into_iter(), redo);
        // The last one is on b alone, the one before on both.
        assert!(at(&a, &b, false) == b.last() && a.last() < b.last());
        b.replay(false, 0, 0);
        assert!(at(&a, &b, false) == a.last() && a.last() == b.last());
        let both = a.last();
        a.replay(false, 0, 0);
        b.replay(false, 0, 0);
        assert_eq!(at(&a, &b, true), both);
        assert!(at(&a, &b, false) == a.last() && b.last().is_none());
        a.replay(true, 0, 0);
        b.replay(true, 0, 0);
        assert!(at(&a, &b, true).is_some_and(|s| Some(s) > both));
        // Something new on a: what was taken back on b is gone.
        a.edit(0);
        assert_eq!(at(&a, &b, true), None);
        a.replay(false, 0, 0);
        assert_eq!(at(&a, &b, true), a.next(0));
    }
}

#[test]
fn page_target_survives_redo_but_not_branching() {
    let mut s = Steps::default();
    s.edit(0);
    let first = s.last().unwrap();
    s.pages.insert(first, "/copy4".into());
    s.replay(false, 0, 0);
    assert_eq!(s.page_instance(s.at(true).unwrap()), Some("/copy4"));
    s.replay(true, 0, 0);
    assert_eq!(s.page_instance(s.last().unwrap()), Some("/copy4"));
    s.replay(false, 0, 0);
    s.edit(0);
    assert_eq!(s.page_instance(first), None);
    assert_eq!(s.page_instance(s.last().unwrap()), None);
}

#[test]
fn replay_order_across_sheets_follows_the_stack_not_the_original_edit_time() {
    let (mut a, mut b) = (Steps::default(), Steps::default());
    a.edit(1);
    let first = a.last();
    b.edit(1);
    let second = b.last();
    a.edit(2);
    let third = a.last();
    a.replay(false, 1, 3);
    assert_eq!(a.last(), third);
    b.replay(false, 1, 2);
    assert_eq!(due([&a, &b].into_iter(), true), second);
    b.replay(true, 2, 3);
    assert_eq!(due([&a, &b].into_iter(), false), second);
    a.replay(true, 3, 4);
    assert_eq!(due([&a, &b].into_iter(), false), first);
    a.replay(false, 4, 5);
    assert_eq!(a.last(), third);
}
