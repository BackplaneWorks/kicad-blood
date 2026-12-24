# KiCad document transactions

Use `kicad_doc.open(text)?` for one KiCad expression. For a KiCad 10.99
`kicad_footprint_lib` file the editable container is the first enclosed
footprint. Insertions stay inside that footprint. Other documents use the
root expression. The editor indexes direct children by lowercase UUID and
preserves original spelling on disk. Repeated UUIDs (including case variants)
and malformed identifiers remain verbatim outside the editable index.
Attempts to upsert an ambiguous ID fail. Unique neighbors remain editable.

After building the C ABI, `python3 scripts/test-doc-library.py` checks exact
open/serialize round trips on local symbol and footprint libraries. Pass
directory paths to select other libraries or set `KB_LIBRARY` to test a
specific shared library.
Children such as footprint pads travel with their parent. Use
`submit(mut src.doc, actor, description, edits)` with `raw(id, expression)`
for a creation or replacement, or `Edit { id, value: .None }` for deletion.
Render with `render(src)?` before saving. Rendering checks the replacement
expression and UUID and retains the original gaps, comments and other nodes.
It does not check KiCad's item schema. The standalone `new()` model also
accepts named field maps, which have no automatic S-expression encoding.

The empty actor means the local person. Give every other session its own actor ID.
Duplicate IDs, noncanonical IDs and missing deletes reject the entire batch.
Otherwise each unheld edit commits in one group and each deferred edit queues
individually. Set `held` and `defer_deletes` from editor state, clear them as
tools finish and call `release(mut doc)` to retry queued work in arrival order.
Read `notices(mut doc, actor, clear)` for deferred, dropped and rebased outcomes. For raw items, concurrent edits to distinct unique
child lists can merge. Conflicts, repeated names and structural changes can
drop the queued edit with a notice. The editor collision prompt and full
protobuf field merge remain separate integration work.

`undo` and `redo` select the newest group for an actor. Use
`undo_actor` and `redo_actor` for structured outcomes. By default a later dependent
edit returns `DEPENDENCY` with the blocking UUID, actor and sequence.
Inverse operations restore per-item version IDs so a later write of identical
bytes still blocks undo, while undoing that write releases the dependency. `changes(doc, since)` returns up
to 4096 recent change summaries. If `lost(doc, since)` is true, refresh the
snapshot. History and queued edits live in memory only.

To follow KiCad's co-edit history rules, call `set_coedit_undo(mut doc, true)`
or `kb_set_coedit_undo(handle, 1)` once per open document. Use false or 0
to switch back. On either stack, replay includes newer groups sharing an
item with the selected group or any of its dependents. The entire chain
must pass version, lease, hold and symbol checks before anything changes.
Groups move newest first, each with its own actor and change event. Agents
whose dependent edits move get an `undo_took_back` notice via `kb_notices`.
It includes the moved group's `seq` and `description`, the selected group's
description in `because`, and the initiating actor in `by` (`person` for
the empty actor). A new personal edit clears redo. An agent edit clears
all redo only if it touches an item on that stack.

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
undoable transaction. It refuses conflicting item holds,
stale revisions or an `UNKNOWN_CHECKPOINT`. Holds, notices and log cursors
are live state and do not rewind. Use `inspect(doc, false)` for undo groups
and `inspect(doc, true)` for redo groups, oldest first.

For bounded replay, call `subscribe(doc, since, max_events)` with the last
processed sequence. Zero requests the default page size of 256. Resume
from the last delivered event, even when `current_seq` is larger. A stale
or future cursor returns `lost` and no events. Fetch a fresh snapshot and
use its sequence before resuming. Reset cursors on document replacement.


## Concurrent editors

A single document owner applies short commits in delivery order. Actors prepare
proposals concurrently from any revision. No transaction holds a document lock
while its client is working. The caller must serialize calls on the same mutable
Blood object and authenticate the actor and human flag.

Pass the observed revision and all touched UUIDs to `atomic`. A stale base can
commit if none of its UUIDs has changed since that revision. Deletions leave
version stamps beyond the 4,096-event window. Use `structural` for edits to
whole-board invariants such as the outline. These require a current revision
and invalidate older proposals. Each change records the actor, base and result
sequence, affected IDs and whether the operation rebased. On conflict, inspect
`conflict_actor`, `conflict_id`, `conflict_seq`, `conflict_region`,
`conflict_token` and the first page of `delta`.

To protect a selection, call `claim(mut doc.leases, actor, human, ids, boxes,
now, ttl)`. Use server monotonic milliseconds for both times and all renewals.
Only trusted human input can preempt agent claims. Pass `atomic_at(mut doc,
base, actor, label, edits, boxes, now)` the old and new occupied rectangles
for every movement. They use closed nanometer bounds and a layer bit mask
where zero spans all layers. The caller supplies geometry from its scene.
The UUID-only entry points cannot infer spatial overlap from arbitrary item
payloads. Include IDs of selected objects in area claims to cover those paths.
Advance the clock with `advance_time(mut doc, now)` before time-sensitive
undo, redo or UUID-only edits. The model remembers transaction envelopes for
lease checks during undo and redo. Claim results carry preempted tokens for
the transport to notify affected clients.

### Deferred geometry

Populate `Edit.regions` with the old and proposed bounds for each edit.
Use `submit_at(mut doc, actor, description, edits, now_ms)` and
`release_at(mut doc, now_ms)` to advance the lease clock with each call.
An active foreign lease rejects submission with `AS_BUSY`. If an item was
deferred by an interactive hold and its region was claimed afterward,
release leaves it queued until the claim expires or clears. Immediate
and deferred groups retain their own regions for later undo and redo.
Atomic transactions check both per-edit regions and any batch envelopes.
Empty bounds retain UUID-only behavior for callers without scene data.

### Incremental invalidation

Each `Change` from `subscribe` or `changes` carries `regions` in commit order
and `dirty_bbox` as their union. Any zero layer mask makes the union span
all layers. An absent box means bounds were unavailable. Consumers should
then query the affected UUIDs or invalidate the full view. The affected
UUIDs are the union of `created`, `modified` and `deleted`.

`touched_nets` contains distinct nonempty net references from both the old
and new items, including nested pads. Names are in first-encounter order.
A numeric-only legacy net reference remains a decimal string. This is a
list of explicit references. Schematic connectivity and nearby copper may
require additional invalidation based on the geometry and UUIDs. Undo and
redo emit fresh summaries with the same regions and reversed or replayed
item changes.
