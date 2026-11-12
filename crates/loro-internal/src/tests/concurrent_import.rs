//! Explicit author clocks provide an oracle independent of DAG traversal/caches.

use std::collections::{BTreeMap, BTreeSet};

use loro_common::ID;

use crate::{loro::ExportMode, version::Frontiers, LoroDoc, VersionVector};

type Clock = BTreeMap<u64, i32>;
type Event = (u64, i32);

fn merge_clock(target: &mut Clock, source: &Clock) {
    for (&peer, &count) in source {
        let entry = target.entry(peer).or_default();
        *entry = (*entry).max(count);
    }
}

fn clock(vv: &VersionVector) -> Clock {
    vv.iter().map(|(&peer, &count)| (peer, count)).collect()
}

fn heads(frontiers: &Frontiers) -> BTreeSet<Event> {
    frontiers.iter().map(|id| (id.peer, id.counter)).collect()
}

fn oracle_heads(version: &Clock, contexts: &BTreeMap<Event, Clock>) -> BTreeSet<Event> {
    let tips: Vec<_> = version.iter().map(|(&p, &count)| (p, count - 1)).collect();
    tips.iter()
        .copied()
        .filter(|&(peer, counter)| {
            !tips.iter().any(|other| {
                *other != (peer, counter)
                    && contexts[other].get(&peer).copied().unwrap_or(0) > counter
            })
        })
        .collect()
}

#[test]
fn frontier_conversion_matches_explicit_author_clocks() {
    let docs: Vec<_> = (0..3).map(|_| LoroDoc::new_auto_commit()).collect();
    let mut clocks = [Clock::new(), Clock::new(), Clock::new()];
    let mut contexts = BTreeMap::new();
    let mut versions = Vec::new();
    // Initial independent commits have tied Lamport clocks. Later peer rotation
    // and partial exchanges create retired peers, same-peer prefixes and branches.
    for round in 0..96 {
        let author = round % 3;
        let peer = (round / 6 * 3 + author + 1) as u64;
        docs[author].set_peer_id(peer).unwrap();
        let counter = clocks[author].get(&peer).copied().unwrap_or(0);
        contexts.insert((peer, counter), clocks[author].clone());
        docs[author]
            .get_map("noise")
            .insert("value", round as i32)
            .unwrap();
        docs[author].commit_then_renew();
        clocks[author].insert(peer, counter + 1);
        assert_eq!(clock(&docs[author].oplog_vv()), clocks[author]);
        versions.push(clocks[author].clone());
        if round >= 3 && round % 4 == 0 {
            let receiver = (author + 1) % 3;
            docs[receiver]
                .import(&docs[author].export(ExportMode::all_updates()).unwrap())
                .unwrap();
            let source = clocks[author].clone();
            merge_clock(&mut clocks[receiver], &source);
            versions.push(clocks[receiver].clone());
        }
    }
    for author in 1..3 {
        docs[0]
            .import(&docs[author].export(ExportMode::all_updates()).unwrap())
            .unwrap();
        let source = clocks[author].clone();
        merge_clock(&mut clocks[0], &source);
    }
    versions.push(clocks[0].clone());
    let snapshot = docs[0].export(ExportMode::Snapshot).unwrap();
    for preparation in [0, 3, versions.len()] {
        let restored = LoroDoc::new_auto_commit();
        restored.import(&snapshot).unwrap();
        let oplog = restored.oplog().lock();
        let dag = &oplog.dag;
        // Preparation queries only populate caches. They supply no expected data.
        for version in versions.iter().take(preparation) {
            let expected: Frontiers = oracle_heads(version, &contexts)
                .into_iter()
                .map(|(p, c)| ID::new(p, c))
                .collect();
            dag.frontiers_to_vv(&expected).unwrap();
        }
        for version in versions.iter().rev() {
            let vv: VersionVector = version.iter().map(|(&p, &c)| (p, c)).collect();
            let expected = oracle_heads(version, &contexts);
            assert_eq!(
                heads(&dag.vv_to_frontiers(&vv)),
                expected,
                "cache preparation={preparation}, version={version:?}"
            );
            let frontier: Frontiers = expected.iter().map(|&(p, c)| ID::new(p, c)).collect();
            assert_eq!(clock(&dag.frontiers_to_vv(&frontier).unwrap()), *version);
            // Include every same-peer prefix, not merely the newest counters.
            let candidates: Frontiers = version
                .iter()
                .flat_map(|(&p, &c)| (0..c).map(move |i| ID::new(p, i)))
                .collect();
            assert_eq!(
                heads(&crate::version::shrink_frontiers(&candidates, dag).unwrap()),
                expected,
                "redundant prefixes, cache preparation={preparation}"
            );
        }
    }
}

#[test]
fn replay_context_matches_authored_clocks_across_skipped_dependencies() {
    use crate::handler::HandlerTrait;
    use loro_common::HasCounterSpan;

    let a = LoroDoc::new_auto_commit();
    a.set_peer_id(1).unwrap();
    a.get_map("noise").insert("seed", 0).unwrap(); // 0@1
    a.commit_then_renew();
    let b = a.fork();
    b.set_peer_id(2).unwrap();
    let c = a.fork();
    c.set_peer_id(3).unwrap();
    b.get_map("noise").insert("transitive", 1).unwrap(); // 0@2
    b.commit_then_renew();
    a.import(&b.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    a.get_map("noise").insert("local", 2).unwrap(); // 1@1
    a.commit_then_renew();
    a.get_text("target").insert_unicode(0, "x").unwrap(); // 2@1
    a.commit_then_renew();
    // One change contains an unrelated op before the retained op.
    a.get_map("noise").insert("mixed", 3).unwrap(); // 3@1
    a.get_text("target").insert_unicode(1, "y").unwrap(); // 4@1
    a.commit_then_renew();
    a.get_movable_list("moves").insert(0, "m").unwrap(); // 5@1
    a.commit_then_renew();
    a.get_movable_list("moves").insert(1, "n").unwrap(); // 6@1
    a.commit_then_renew();
    a.get_movable_list("moves").mov(0, 1).unwrap(); // 7@1
    a.get_movable_list("moves").set(0, "N").unwrap(); // 8@1
    a.get_map("noise").insert("mixed-list", 5).unwrap(); // 9@1
    a.get_movable_list("moves").insert(2, "o").unwrap(); // 10@1
    a.commit_then_renew();
    let historical: Clock = [(1, 11), (2, 1)].into();
    assert_eq!(clock(&a.oplog_vv()), historical);
    c.get_text("target").insert_unicode(0, "z").unwrap(); // 0@3
    c.commit_then_renew();
    c.get_map("noise").insert("concurrent", 4).unwrap(); // 1@3
    c.get_movable_list("moves").insert(0, "q").unwrap(); // 2@3
    c.commit_then_renew();
    a.import(&c.export(ExportMode::all_updates()).unwrap())
        .unwrap();
    let text_contexts: BTreeMap<Event, Clock> = [
        ((1, 2), [(1, 2), (2, 1)].into()),
        ((1, 4), [(1, 4), (2, 1)].into()),
        ((3, 0), [(1, 1)].into()),
    ]
    .into();
    let list_contexts: BTreeMap<Event, Clock> = [
        ((1, 5), [(1, 5), (2, 1)].into()),
        ((1, 6), [(1, 6), (2, 1)].into()),
        ((1, 7), [(1, 7), (2, 1)].into()),
        ((1, 8), [(1, 8), (2, 1)].into()),
        ((1, 10), [(1, 10), (2, 1)].into()),
        ((3, 2), [(1, 1), (3, 2)].into()),
    ]
    .into();
    let latest: Clock = [(1, 11), (2, 1), (3, 3)].into();
    assert_eq!(clock(&a.oplog_vv()), latest);
    let bytes = a.export(ExportMode::Snapshot).unwrap();
    for restored in [false, true] {
        let copy = LoroDoc::new_auto_commit();
        copy.import(&bytes).unwrap();
        let doc = if restored { &copy } else { &a };
        let targets = [
            (doc.get_text("target").idx(), &text_contexts),
            (doc.get_movable_list("moves").idx(), &list_contexts),
        ];
        let oplog = doc.oplog().lock();
        for (idx, expected) in targets {
            for target in [&historical, &latest] {
                let vv: VersionVector = target.iter().map(|(&p, &c)| (p, c)).collect();
                let frontiers = oplog.dag.vv_to_frontiers(&vv);
                let (_, iter) = oplog.iter_from_replay_base_causally_filtered(
                    &VersionVector::default(),
                    &Frontiers::default(),
                    &vv,
                    &frontiers,
                    Some(idx),
                );
                let mut observed = BTreeMap::new();
                for (change, (start, end), context) in iter {
                    for op in change
                        .ops
                        .iter()
                        .filter(|op| op.container == idx && op.counter >= start && op.counter < end)
                    {
                        for counter in op.counter.max(start)..op.ctr_end().min(end) {
                            let mut causal = context.borrow().clone();
                            causal.extend_to_include_end_id(ID::new(change.id.peer, counter));
                            assert!(observed
                                .insert((change.id.peer, counter), clock(&causal))
                                .is_none());
                        }
                    }
                }
                let retained: BTreeMap<_, _> = expected
                    .iter()
                    .filter(|((p, c), _)| target.get(p).copied().unwrap_or(0) > *c)
                    .map(|(&id, context)| (id, context.clone()))
                    .collect();
                assert_eq!(observed, retained, "restored={restored}, target={target:?}");
            }
        }
    }
}
