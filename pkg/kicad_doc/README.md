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
