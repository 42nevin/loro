---
"loro-crdt": patch
---

Integrate native COW branches with current fallible history queries and lazy
snapshot decoding. Reuse main's concurrent-import optimizations, remove the
retired arena-value implementation, and preserve immutable branch-local DAG
vectors and parsed headers. Declare the in-tree native support crates directly
so external Git consumers receive the same implementation as workspace tests.
