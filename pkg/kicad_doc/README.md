# KiCad document transactions

Use `kicad_doc.open(text)?` for a single board or schematic expression.
`Source.doc` indexes immediate children with canonical lowercase UUIDs.
Children such as footprint pads travel with their parent. Use
`submit(mut src.doc, actor, description, edits)` with `raw(id, expression)`
for a creation or replacement, or `Edit { id, value: .None }` for deletion.
Render with `render(src)?` before saving. Rendering checks the replacement
expression and UUID and retains the original gaps, comments and other nodes.
It does not check KiCad's item schema. The standalone `new()` model also
accepts named field maps, which have no automatic S-expression encoding.

The empty actor means the person. An exclusive hold rejects agent batches.
Duplicate IDs, noncanonical IDs and missing deletes reject the entire batch.
Otherwise each unheld edit commits in one group and each deferred edit queues
individually. Set `held` and `defer_deletes` from editor state, clear them as
tools finish and call `release(mut doc)` to retry queued work in arrival order.
Read `notices(mut doc, actor, clear)` for deferred, dropped, rebased and
undo_took_back outcomes. For raw items, concurrent edits to distinct unique
child lists can merge. Conflicts, repeated names and structural changes can
drop the queued edit with a notice. The editor collision prompt and full
protobuf field merge remain separate integration work.

`undo` and `redo` select the newest group for an actor. A person's undo can
invalidate later overlapping agent groups. `changes(doc, since)` returns up
to 4096 recent change summaries. If `lost(doc, since)` is true, refresh the
snapshot. History and queued edits live in memory only.

Run `scripts/test-core.sh` with board and schematic paths, or omit them to
exercise the local three-project corpus. The probe changes only memory.

## Strict transactions

Use `atomic(mut doc, expected, actor, description, edits)` for an all-or-none
batch. Pass the last observed `sequence(doc)` as `expected`. The returned
`Outcome` contains a status string, the current sequence and the number of
distinct items changed. Repeated IDs compose in request order. A net no-op
does not advance the sequence. A failed batch changes neither the undo
stack nor the deferred queue. Possible failures are `STALE`, `BUSY`,
`INVALID_ID`, `INVALID_ITEM` and `MISSING_ITEM`. For file-backed documents
use `raw` for every upsert. The model validates a supplied sexpr field's
syntax and UUID, without interpreting its KiCad-specific payload.

`checkpoint(mut doc, name)` captures a named in-memory copy of committed
items. Neither a blank nor a duplicate name is accepted. `revision(doc, name)`
reports its sequence and `forget(mut doc, name)` releases it. Restoring via
`restore(mut doc, expected, actor, name)` commits the difference as one
undoable transaction. It refuses pending deferred work, conflicting holds,
stale revisions or an `UNKNOWN_CHECKPOINT`. Holds, notices and log cursors
are live state and do not rewind. Use `inspect(doc, false)` for undo groups
and `inspect(doc, true)` for redo groups, oldest first.

For bounded replay, call `subscribe(doc, since, max_events)` with the last
processed sequence. Zero requests the default page size of 256. Resume
from the last delivered event, even when `current_seq` is larger. A stale
or future cursor returns `lost` and no events. Fetch a fresh snapshot and
use its sequence before resuming. Reset cursors on document replacement.
