//! PCB groups have UUIDs and locks but no geometry. Keep the visible item
//! selectable by its own id, and resolve inherited locks to the group that
//! owns them so Unlock doesn't rewrite an unrelated member property.
use super::*;

#[derive(Default)]
pub(super) struct Groups {
    parent: HashMap<u64, u64>,
    count: HashMap<u64, usize>,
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
            groups
                .count
                .insert(id, members.items().len().saturating_sub(1));
            for j in 1..members.items().len() {
                if let Some(member) =
                    uuid_words(&members.arg(j - 1)).and_then(|k| doc.stable.get(&k))
                    && doc.index.contains_key(member)
                    && *member != id
                {
                    groups.parent.insert(*member, id);
                }
            }
        }
        Ok(groups)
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
    fn nearest_group_lock_and_cycles() {
        let mut g = Groups {
            parent: HashMap::from([(1, 2), (2, 3)]),
            count: HashMap::from([(2, 1), (3, 1)]),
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
        assert_eq!(doc.kind(owner).unwrap(), ("group".into(), false));
        assert!(
            doc.properties(owner)
                .unwrap()
                .iter()
                .any(|f| f.0 == "Members" && f.1 == ids.len().to_string())
        );
        assert_eq!(
            clipboard::Clip::parse(&doc.copy_out(&[owner], [0.; 2]).unwrap())
                .unwrap()
                .left_out,
            0
        );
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
