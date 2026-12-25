//! PCB groups have UUIDs and locks but no geometry. Keep the visible item
//! selectable by its own id, and resolve inherited locks to the group that
//! owns them so Unlock doesn't rewrite an unrelated member property.
use super::*;
use super::board_edits::{Batch, identity};
use std::collections::HashSet;
use crate::editors::sexpr::{Sexpr, list, quote};

#[derive(Default)]
pub(super) struct Groups {
    parent: HashMap<u64, u64>,
    count: HashMap<u64, usize>,
    /// The groups that have a tuning pattern or via stack in them, by its UUID. As those are not drawn,
    /// their tracks and vias count as members of the group.
    made: HashMap<(u64, u64), u64>,
}

impl Groups {
    pub(super) fn read(doc: &Doc) -> R<Self> {
        let mut groups = Self::default();
        for (i, &raw) in doc.items.iter().enumerate() {
            if raw.kind != KB_ITEM_GROUP
                || raw.parent != KB_NONE
                || (raw.uuid_hi, raw.uuid_lo) == (0, 0)
            {
                continue;
            }
            let id = doc.ids[i];
            let node = doc.expression(raw)?;
            let Some(members) = node.get("members") else {
                continue;
            };
            // Some files name the tracks of a pattern next to it.
            let mut all = HashSet::new();
            for j in 1..members.items().len() {
                let Some(key) = uuid_words(&members.arg(j - 1)) else { continue };
                let drawn = |k: &(u64, u64)| doc.stable.get(k).copied().filter(|m| *m != id && doc.index.contains_key(m));
                if let Some(n) = doc.made_node(key) {
                    let within = via_stacks::members(&n);
                    all.extend(within.iter().copied());
                    groups.parent.extend(within.iter().filter_map(drawn).map(|m| (m, id)));
                    groups.made.insert(key, id);
                } else {
                    all.insert(key);
                    groups.parent.extend(drawn(&key).map(|m| (m, id)));
                }
            }
            groups.count.insert(id, all.len());
        }
        Ok(groups)
    }

    /// Find the nearest group containing the entire selection. When expanding
    /// an already selected group, step out by one nesting level.
    pub(super) fn enclosing(&self, ids: &[u64], expand: bool) -> R<Option<(u64, Vec<u64>)>> {
        let Some(&first) = ids.first() else {
            return Ok(None);
        };
        if self.count.is_empty() {
            return Ok(None);
        }
        let selected: BTreeSet<_> = ids.iter().copied().collect();
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        for (&member, &parent) in &self.parent {
            children.entry(parent).or_default().push(member);
        }
        let mut current = if self.count.contains_key(&first) {
            Some(first)
        } else {
            self.parent.get(&first).copied()
        };
        let mut visited = BTreeSet::new();
        let mut last = None;
        while let Some(group) = current {
            if !visited.insert(group) {
                return Err("Circular group membership".into());
            }
            let mut pending = vec![group];
            let mut all = BTreeSet::new();
            let mut leaves = vec![];
            while let Some(id) = pending.pop() {
                if !all.insert(id) {
                    return Err("Circular group membership".into());
                }
                if let Some(&count) = self.count.get(&id) {
                    let direct = children.get(&id).map(Vec::as_slice).unwrap_or_default();
                    if direct.len() != count {
                        return Err("This group has missing members".into());
                    }
                    pending.extend_from_slice(direct);
                } else {
                    leaves.push(id);
                }
            }
            if selected.is_subset(&all) {
                leaves.sort_unstable();
                let complete = leaves.iter().all(|id| selected.contains(id));
                if !expand || !complete {
                    return Ok(Some((group, leaves)));
                }
                last = Some((group, leaves));
            }
            current = self.parent.get(&group).copied();
        }
        Ok(last)
    }

    /// Delete the non-drawing owners of fully selected groups in the same
    /// transaction. Explicitly included owners (Cut) are only sent once.
    pub(super) fn deletion(&self, ids: &[u64]) -> Vec<u64> {
        if self.count.is_empty() {
            return ids.to_vec();
        }
        let mut selected = BTreeSet::new();
        let mut out: Vec<_> = ids
            .iter()
            .copied()
            .filter(|&id| selected.insert(id))
            .collect();
        let mut pending = out.clone();
        let mut remaining = self.count.clone();
        while let Some(id) = pending.pop() {
            if let Some(parent) = self.parent.get(&id)
                && let Some(n) = remaining.get_mut(parent)
            {
                *n = n.saturating_sub(1);
                if *n == 0 && selected.insert(*parent) {
                    pending.push(*parent);
                    out.push(*parent);
                }
            }
        }
        out
    }

    /// These, with what is in the groups among them, however deep, in the place of those.
    pub(super) fn leaves(&self, ids: &[u64]) -> Vec<u64> {
        let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
        if ids.iter().any(|id| self.count.contains_key(id)) {
            self.parent.iter().for_each(|(member, group)| children.entry(*group).or_default().push(*member));
        }
        children.values_mut().for_each(|all| all.sort_unstable());
        let (mut seen, mut out) = (HashSet::new(), vec![]);
        let mut pending: Vec<u64> = ids.iter().rev().copied().collect();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if self.count.contains_key(&id) {
                pending.extend(children.get(&id).into_iter().flatten().rev());
            } else {
                out.push(id);
            }
        }
        out
    }

    pub(super) fn contains_member(&self, id: u64) -> bool {
        self.parent.contains_key(&id)
    }

    fn locked_parent(&self, mut id: u64, locked: impl Fn(u64) -> bool) -> Option<u64> {
        // Cyclic membership in a damaged document must never stall the editor.
        for _ in 0..self.count.len() {
            id = *self.parent.get(&id)?;
            if locked(id) {
                return Some(id);
            }
        }
        None
    }
}

impl Doc {
    /// Every group lists what a batch leaves of it: without what goes, and with the new pieces of
    /// what was in it. One that has nothing left goes as well.
    pub(super) fn settle_groups(&self, batch: &mut Batch) -> R<()> {
        // A piece may have been dropped again, as a loop or a loose end.
        let there: HashSet<String> = batch.put.iter().filter_map(identity).map(|u| u.arg(0)).collect();
        batch.born.retain(|b| there.contains(&b.0));
        // One that was to go with all that it had stays for the pieces of it.
        let kept: BTreeSet<u64> = batch.born.iter().filter_map(|b| self.groups.parent.get(&b.1).copied()).collect();
        batch.gone.retain(|t| self.stable.get(&(t.uuid_hi, t.uuid_lo)).is_none_or(|id| !kept.contains(id)));
        let mut told: BTreeMap<u64, (Vec<(u64, u64)>, Vec<String>)> = BTreeMap::new();
        for t in &batch.gone {
            let key = (t.uuid_hi, t.uuid_lo);
            if let Some(group) = self.stable.get(&key).and_then(|id| self.groups.parent.get(id)).or_else(|| self.groups.made.get(&key)) {
                told.entry(*group).or_default().0.push(key);
            }
        }
        for (uuid, from) in &batch.born {
            if let Some(group) = self.groups.parent.get(from) {
                told.entry(*group).or_default().1.push(uuid.clone());
            }
        }
        while let Some((group, (less, more))) = told.pop_first() {
            let raw = self.get(group)?;
            let same = |n: &Sexpr| identity(n).and_then(|u| uuid_words(&u.arg(0))) == Some((raw.uuid_hi, raw.uuid_lo));
            let at = batch.put.iter().position(same);
            let mut n = match at {
                Some(i) => batch.put[i].clone(),
                None => self.expression(raw)?,
            };
            let members = n.get("members").ok_or("A group without members")?;
            let mut all: Vec<String> = (1..members.items().len()).map(|j| members.arg(j - 1)).filter(|m| uuid_words(m).is_none_or(|k| !less.contains(&k))).collect();
            all.extend(more);
            // As KiCad files them.
            all.sort();
            all.dedup();
            let going = batch.gone.iter().any(|t| (t.uuid_hi, t.uuid_lo) == (raw.uuid_hi, raw.uuid_lo));
            if going || all.is_empty() {
                if !going {
                    batch.gone.push(raw);
                    if let Some(outer) = self.groups.parent.get(&group) {
                        told.entry(*outer).or_default().0.push((raw.uuid_hi, raw.uuid_lo));
                    }
                }
                continue;
            }
            n.set(list("members", all.iter().map(|m| quote(m))));
            match at {
                Some(i) => batch.put[i] = n,
                None => {
                    // The person holds what was made, not the group.
                    if batch.made.is_empty() {
                        batch.made = (0..batch.put.len()).collect();
                    }
                    batch.put.push(n);
                }
            }
        }
        Ok(())
    }

    pub(super) fn inherited_lock(&self, id: u64) -> Option<u64> {
        self.groups.locked_parent(id, |owner| {
            self.get(owner).is_ok_and(|t| t.flags & KB_FLAG_LOCKED != 0)
        })
    }

    fn group_label(&self, id: u64) -> R<String> {
        let raw = self.get(id)?;
        let name = self.text_at(raw.name_off, raw.name_len)?;
        Ok(if name.is_empty() {
            format!("Unnamed · {:08x}", raw.uuid_hi >> 32)
        } else {
            name.to_owned()
        })
    }

    pub(super) fn group_fields(&self, id: u64, fields: &mut Properties) -> R<()> {
        if let Some(count) = self.groups.count.get(&id) {
            fields.retain(|f| !matches!(f.0.as_str(), "X" | "Y" | "Angle" | "Net"));
            if let Some(name) = fields.iter_mut().find(|f| f.0 == "Name") {
                name.1 = self.group_label(id)?;
            }
            fields.push(("Members".into(), count.to_string(), false));
        }
        if let Some(&parent) = self.groups.parent.get(&id) {
            let label = self.group_label(parent)?;
            fields.push(("Group".into(), label, false));
            if self.inherited_lock(id).is_some() {
                if let Some(lock) = fields.iter_mut().find(|f| f.0 == "Locked") {
                    lock.1 = "yes".into();
                }
                fields.push(("Locked by".into(), "Group".into(), false));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_selection_walks_outwards_without_splitting_groups() {
        let mut g = Groups {
            parent: HashMap::from([(1, 10), (2, 10), (10, 11), (3, 11)]),
            count: HashMap::from([(10, 2), (11, 2)]),
            ..Default::default()
        };
        assert_eq!(g.enclosing(&[1], true).unwrap(), Some((10, vec![1, 2])));
        assert_eq!(
            g.enclosing(&[1, 2], true).unwrap(),
            Some((11, vec![1, 2, 3]))
        );
        assert_eq!(g.enclosing(&[1, 2], false).unwrap(), Some((10, vec![1, 2])));
        assert_eq!(g.enclosing(&[1, 4], true).unwrap(), None);
        assert_eq!(g.deletion(&[1, 2, 3]), [1, 2, 3, 10, 11]);
        assert_eq!(g.deletion(&[1]), [1]);
        g.parent.insert(11, 10);
        assert!(g.enclosing(&[1], true).is_err());
    }

    #[test]
    fn groups_stand_for_what_is_in_them() {
        let groups = Groups { parent: [(1, 10), (2, 10), (10, 20), (3, 20), (30, 30)].into(), count: [(10, 2), (20, 2), (30, 1)].into(), ..Default::default() };
        assert_eq!(groups.leaves(&[20, 4]), [3, 1, 2, 4]);
        assert_eq!(groups.leaves(&[2, 10]), [2, 1]);
        assert_eq!(groups.leaves(&[4, 1]), [4, 1]);
        assert!(groups.leaves(&[30]).is_empty(), "a group in itself does not hang");
    }
    #[test]
    fn nearest_group_lock_and_cycles() {
        let mut g = Groups {
            parent: HashMap::from([(1, 2), (2, 3)]),
            count: HashMap::from([(2, 1), (3, 1)]),
            ..Default::default()
        };
        assert_eq!(g.locked_parent(1, |id| id == 3), Some(3));
        assert_eq!(g.locked_parent(1, |_| true), Some(2));
        g.parent.insert(3, 2);
        assert_eq!(g.locked_parent(1, |_| false), None);
    }

    #[test]
    #[ignore = "KICAD_TEST_GROUP_BOARD points to multichannel_mixer and Blood supports group owners"]
    fn group_owner_locks_members_and_unlocks_as_one() {
        let mut doc = Document::open(&PathBuf::from(
            std::env::var_os("KICAD_TEST_GROUP_BOARD").unwrap(),
        ))
        .unwrap();
        let before = doc.text().unwrap();
        let root = sexpr::parse(&before).unwrap();
        let g = root.all("group").next().unwrap();
        let owner = doc.find(&g.get("uuid").unwrap().arg(0)).unwrap();
        let members = g.get("members").unwrap();
        let ids: Vec<_> = (1..members.items().len())
            .map(|j| doc.find(&members.arg(j - 1)).unwrap())
            .collect();
        let (parent, selection) = doc.parent_group(&ids[..1], true).unwrap().unwrap();
        assert_eq!(owner, parent);
        assert_eq!(
            selection.iter().copied().collect::<BTreeSet<_>>(),
            ids.iter().copied().collect()
        );
        doc.apply(&Edit::Move {
            ids: selection.clone(),
            delta: [1., 2.],
        })
        .unwrap();
        assert_eq!(
            doc.parent_group(&selection, false).unwrap(),
            Some((owner, selection.clone()))
        );
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        doc.apply(&Edit::Delete { ids: selection }).unwrap();
        assert!(doc.find(&g.get("uuid").unwrap().arg(0)).is_err());
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
        assert_eq!(doc.kind(owner).unwrap(), ("group".into(), false));
        assert!(
            doc.properties(owner)
                .unwrap()
                .iter()
                .any(|f| f.0 == "Members" && f.1 == ids.len().to_string())
        );
        assert!(clipboard::Clip::parse(&doc.copy_out(&[owner], [0.; 2]).unwrap()).is_ok());
        doc.apply(&Edit::SetProperty {
            id: owner,
            key: "Locked".into(),
            value: "yes".into(),
        })
        .unwrap();
        assert!(doc.kind(owner).unwrap().1);
        assert!(ids.iter().all(|&i| doc.kind(i).unwrap().1));
        assert!(
            doc.properties(ids[0])
                .unwrap()
                .iter()
                .any(|f| f.0 == "Locked by")
        );
        doc.apply(&Edit::SetProperties {
            changes: ids
                .iter()
                .map(|&i| (i, "Locked".into(), "no".into()))
                .collect(),
        })
        .unwrap();
        assert!(!doc.kind(owner).unwrap().1);
        assert!(ids.iter().all(|&i| !doc.kind(i).unwrap().1));
        doc.undo().unwrap();
        assert!(doc.kind(owner).unwrap().1);
        doc.undo().unwrap();
        assert!(doc.text().unwrap() == before);
    }
}
