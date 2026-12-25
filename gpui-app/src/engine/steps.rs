//! The person's steps, numbered over all files, so that several sheets have one order of undoing.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);
thread_local! {
    static SAME: RefCell<Option<Arc<Group>>> = const { RefCell::new(None) };
}

fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

// Blood keeps a separate redo stack for each document. If an overlapping
// agent edit clears one stack, every sheet of that action must stop offering
// redo, even if the others still have their local entries.
#[derive(Debug)]
struct Group {
    step: u64,
    invalid: AtomicBool,
}

/// Whatever `change` does to any number of files is one step.
pub fn together<T>(change: impl FnOnce() -> T) -> T {
    if SAME.with_borrow(Option::is_some) {
        return change();
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            SAME.take();
        }
    }
    let _end = Reset;
    SAME.set(Some(Arc::new(Group {
        step: next(),
        invalid: AtomicBool::new(false),
    })));
    change()
}

#[derive(Clone, Debug)]
struct Entry {
    // Shared by all files in one user action.
    step: u64,
    group: Option<Arc<Group>>,
    // Current group identity in this document's Blood history.
    revision: u64,
    // Global order in which the entry reached its current stack.
    order: u64,
}

impl Entry {
    fn can_redo(&self, edited: u64) -> bool {
        self.order > edited
            && !self
                .group
                .as_ref()
                .is_some_and(|g| g.invalid.load(Ordering::Relaxed))
    }
}

/// What is the same for all views of a file: which step each revision belongs to, so that they agree, and
/// those of refused changes, which are offered nowhere.
#[derive(Debug, Default)]
struct Common {
    steps: BTreeMap<u64, (u64, Option<Arc<Group>>)>,
    refused: BTreeSet<u64>,
}
/// As far back as Blood tells what was changed.
const KEPT: usize = 4096;

/// Those of one file.
#[derive(Clone, Debug, Default)]
pub struct Steps {
    common: Arc<Mutex<Common>>,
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
    /// For another view of the same file, to be filled from its log.
    pub(super) fn beside(&self) -> Self {
        Self { common: self.common.clone(), ..Self::default() }
    }
    pub(crate) fn page_instance(&self, step: u64) -> Option<&str> {
        self.pages.get(&step).map(String::as_str)
    }

    pub(super) fn edit(&mut self, revision: u64) {
        let mut common = self.common.lock().unwrap_or_else(|e| e.into_inner());
        let (step, group) = match common.steps.get(&revision).filter(|_| revision != 0) {
            // Made in another view.
            Some(known) => known.clone(),
            None => {
                let group = SAME.with_borrow(Clone::clone);
                let step = group.as_ref().map_or_else(next, |g| g.step);
                common.steps.insert(revision, (step, group.clone()));
                if common.steps.len() > KEPT {
                    common.steps.pop_first();
                }
                (step, group)
            }
        };
        drop(common);
        self.edited = step;
        self.done.push(Entry {
            step: self.edited,
            group,
            revision,
            order: self.edited,
        });
        self.clear_redo();
    }

    pub(super) fn clear_redo(&mut self) {
        for entry in self.undone.drain(..) {
            if let Some(group) = entry.group {
                group.invalid.store(true, Ordering::Relaxed);
            }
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
        if self.common.lock().unwrap_or_else(|e| e.into_inner()).refused.contains(&revision) {
            return;
        }
        to.push(Entry {
            step: entry.step,
            group: entry.group,
            revision,
            order: next(),
        });
    }
    /// The step taken back last never was: the change it belonged to was refused.
    pub(super) fn forget(&mut self) {
        if let Some(entry) = self.undone.pop() {
            self.common.lock().unwrap_or_else(|e| e.into_inner()).refused.insert(entry.revision);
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
            .filter(|u| u.can_redo(edited))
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
        .filter(|e| e.can_redo(edited))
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

#[test]
fn losing_a_group_on_one_sheet_only_blocks_that_group() {
    let (mut a, mut b, mut c) = (Steps::default(), Steps::default(), Steps::default());
    c.edit(1);
    let independent = c.last();
    together(|| {
        a.edit(1);
        together(|| b.edit(1));
    });
    assert_eq!(a.last(), b.last());
    a.replay(false, 1, 2);
    b.replay(false, 1, 2);
    c.replay(false, 1, 2);
    a.clear_redo();
    assert_eq!(b.at(true), None);
    assert_eq!(due([&a, &b, &c].into_iter(), true), independent);
}
