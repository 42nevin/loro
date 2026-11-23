---
"loro-crdt": patch
---

Return `HistoryCleared` for a deleted cursor whose recovery needs history before
a shallow snapshot root. Reject an open explicit transaction in `fork_cow`
without committing it or creating a branch. Pending auto-commit edits still
commit on the source and are included in the branch.
