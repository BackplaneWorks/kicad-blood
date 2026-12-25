//! Which pane answers a request that belongs to an agent's transaction. A document may be open in several
//! panes, and a pane may show another one before the transaction ends.
use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

/// One that no other pane gives.
pub(super) fn next_number() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl KicadBloodPane {
    fn all_schematics(&self) -> impl Iterator<Item = &Sheet> {
        self.sheets.get(&EditorMode::Schematic).into_iter().chain(self.parked_schematics.values())
    }
    /// Whether everything a transaction changes is open here.
    fn has(&self, tx: &Transaction) -> bool {
        if tx.mode == EditorMode::Pcb {
            return self.sheets.get(&tx.mode).is_some_and(|s| s.doc.handle() == tx.on);
        }
        self.all_schematics().any(|s| s.doc.handle() == tx.on)
            && tx.pending.iter().all(|p| self.all_schematics().any(|s| s.doc.path() == p.path))
    }
    /// The transaction this actor has open here on that document. One on a schematic is on all of its sheets.
    pub(super) fn open_transaction(&self, actor: &str, mode: EditorMode, on: u64) -> Option<u64> {
        let same = |t: &Transaction| t.on == on || mode == EditorMode::Schematic && self.all_schematics().any(|s| s.doc.handle() == on);
        self.transactions.iter().find(|(_, t)| t.actor == actor && t.mode == mode && same(t)).map(|t| *t.0)
    }
    /// The history of a document is an actor's own only while nothing would have to be taken back from it.
    pub(super) fn history_free(&self, mode: EditorMode, actor: &str) -> Result<(), String> {
        let on = self.sheets.get(&mode).ok_or("That document is not open")?.doc.handle();
        match self.open_transaction(actor, mode, on) {
            Some(id) => Err(format!("Transaction {id} is open: commit it or roll it back first")),
            None => Ok(()),
        }
    }
    fn names(&self, tx: &Transaction, name: &str) -> bool {
        match self.target(Some(name), false) {
            Ok(EditorMode::Pcb) => tx.mode == EditorMode::Pcb && self.has(tx),
            Ok(mode) => mode == tx.mode,
            Err(_) => tx.mode == EditorMode::Schematic
                && self.parked_schematics.keys().any(|p| p == Path::new(name) || p.file_name().is_some_and(|f| f == name)),
        }
    }
    /// The request as this pane is to answer it, and whether no other pane is to be asked. `None` when it
    /// was answered or went to the pane that has its transaction.
    pub(super) fn for_transaction(&mut self, mut request: IpcEnvelope, window: &mut Window, cx: &mut Context<Self>) -> Option<(IpcEnvelope, bool)> {
        use IpcCommand::*;
        let actor = request.actor.clone().unwrap_or_else(|| "agent".into());
        let closing = match request.command {
            TxCommit { tx_id } | TxRollback { tx_id } => Some(if tx_id == 0 { request.tx_id.unwrap_or(0) } else { tx_id }),
            _ => None,
        };
        if closing.is_none() && !matches!(request.command, TxBegin { .. } | EditApply { .. } | Undo | Redo | UndoActor { .. } | RedoActor { .. }) {
            return Some((request, false));
        }
        let give = |to: Entity<Self>, request, cx: &mut Context<Self>| window.defer(cx, move |window, cx| to.update(cx, |p, cx| p.handle(request, window, cx)));
        let Some(id) = closing.or(request.tx_id) else {
            // Without a number: the document may have one all the same, begun here or in another pane. It is
            // not sent there, since that pane may show something else by now.
            let Ok(mode) = self.target(request.document.as_deref(), true) else { return Some((request, false)) };
            let on = self.sheets.get(&mode)?.doc.handle();
            let open = self.open_transaction(&actor, mode, on)
                .or_else(|| self.other_panes().iter().find_map(|p| p.read(cx).open_transaction(&actor, mode, on)));
            let Some(id) = open else { return Some((request, false)) };
            let why = match request.command {
                TxBegin { .. } => format!("{actor} already has a transaction open: {id}"),
                EditApply { .. } => format!("Transaction {id} is open; pass its tx_id"),
                _ => format!("Transaction {id} is open: commit it or roll it back first"),
            };
            request.reply_err(why);
            return None;
        };
        let Some(tx) = self.transactions.get(&id) else {
            let Some(owner) = self.other_panes().into_iter().find(|p| p.read(cx).transactions.contains_key(&id)) else {
                request.reply_err("No such transaction");
                return None;
            };
            give(owner, request, cx);
            return None;
        };
        if tx.actor != actor {
            request.reply_err("No such transaction");
            return None;
        }
        if !self.has(tx) {
            // Another tab was turned to here meanwhile.
            let next = self.other_panes().into_iter().find(|p| p.read(cx).has(tx));
            if let Some(next) = next {
                let tx = self.transactions.remove(&id).expect("just found");
                next.update(cx, |p, _| p.transactions.insert(id, tx));
                give(next, request, cx);
                return None;
            }
            // What a board has of it stays, as after a commit.
            let kept = matches!(request.command, TxCommit { .. }) && tx.pending.is_empty();
            let (file, edits) = (tx.path.display().to_string(), tx.edits);
            if closing.is_some() {
                self.transactions.remove(&id);
            }
            if kept {
                request.reply_ok(json!({ "edits": edits }));
            } else {
                request.reply_err(format!("{file}, which transaction {id} is on, was closed"));
            }
            return None;
        }
        match &request.document {
            Some(name) if !self.names(tx, name) => {
                let why = format!("Transaction {id} is on {}, not on {name}", tx.path.display());
                request.reply_err(why);
                return None;
            }
            Some(_) => {}
            None if matches!(&request.command, EditApply { params, .. } if params.get("sheet_path").is_some()) => {}
            None => request.document = self.sheets.get(&tx.mode).map(|s| s.doc.path().to_string_lossy().into_owned()),
        }
        Some((request, true))
    }
    /// This pane is closing: another one that has the documents of its transactions takes them over.
    pub(super) fn leave_transactions(&mut self, cx: &mut Context<Self>) {
        for (id, tx) in std::mem::take(&mut self.transactions) {
            if let Some(next) = self.other_panes().into_iter().find(|p| p.read(cx).has(&tx)) {
                next.update(cx, |p, _| p.transactions.insert(id, tx));
            }
        }
    }
}
