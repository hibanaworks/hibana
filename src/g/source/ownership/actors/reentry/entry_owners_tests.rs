use super::super::super::{Message, compile_actor_image_into};
use super::*;

fn key(component: u16, role: u8) -> EndpointKey {
    EndpointKey { component, role }
}

fn send(from: EndpointKey, to: EndpointKey, payload: Payload) -> Source<'static> {
    Source::Send(Message {
        from,
        to,
        label: 1,
        payload,
    })
}

// The previous nested traversal and eligibility order, with an empty cache.
// All recursive semantic checks are identical to production; this compares
// the new eager cache against their original demand-driven owner queries.
fn uncached_nested<const E: usize>(
    checker: &Checker<'_, E>,
    source: &Source<'_>,
    start: usize,
    selections: &mut [Option<Arm>; E],
    interval: (usize, usize),
) -> Option<(usize, EndpointKey)> {
    if start >= interval.1 || start + source.event_count() <= interval.0 {
        return None;
    }
    match source {
        Source::Send(_) => None,
        Source::Seq(left, right, _) | Source::Par(left, right, _) => {
            match uncached_nested(checker, left, start, selections, interval) {
                None => uncached_nested(
                    checker,
                    right,
                    start + left.event_count(),
                    selections,
                    interval,
                ),
                conflict => conflict,
            }
        }
        Source::Route { left, right, .. } => {
            let split = start + left.event_count();
            selections[split] = Some(Arm::Left);
            let mut conflict = uncached_nested(checker, left, start, selections, interval);
            if conflict.is_none() {
                selections[split] = Some(Arm::Right);
                conflict = uncached_nested(checker, right, split, selections, interval);
            }
            selections[split] = None;
            conflict
        }
        Source::Roll(inner, _) => {
            if start >= interval.0 {
                let end = start + inner.event_count();
                for symbol in checker.query.symbols.iter().flatten() {
                    let role = symbol.key.role as usize;
                    let first = checker.transfer_offsets[role];
                    let stop = checker.transfer_offsets[role + 1];
                    if matches!(symbol.kind, EndpointKind::Delegated)
                        && first < stop
                        && checker.transfer_events[stop - 1] as usize >= end
                        && checker.uses_in(symbol.key, (start, end))
                    {
                        let body = Body {
                            source: inner,
                            start,
                            key: symbol.key,
                            entry_owners: &EntryOwners::EMPTY,
                        };
                        if !checker.selected_body(
                            &body,
                            selections,
                            (None, None),
                            (start, checker.departure_limit(&body)),
                        ) {
                            return Some((start, symbol.key));
                        }
                    }
                }
            }
            uncached_nested(checker, inner, start, selections, interval)
        }
    }
}

fn compare_first_conflict<const E: usize>(checker: &Checker<'_, E>) {
    let events = checker.root.event_count();
    let expected = uncached_nested(checker, checker.root, 0, &mut [None; E], (0, events));
    assert_eq!(checker.conflict_in((0, events)), expected);
    for begin in 0..events {
        assert_eq!(
            checker.conflict_in((begin, begin + 1)),
            uncached_nested(checker, checker.root, 0, &mut [None; E], (begin, begin + 1)),
        );
    }
}

#[test]
fn role_slots_require_the_full_component_and_preserve_actor_255() {
    let mut owners = EntryOwners::EMPTY;
    for role in [0, 1, 127, 255] {
        let first = key(0, role);
        let second = key(u16::MAX, role);
        assert_eq!(owners.get(first), None);
        owners.insert(first, 255);
        assert_eq!(owners.get(first), Some(255));
        assert_eq!(owners.get(second), None);
        owners.insert(second, 0);
        assert_eq!(owners.get(first), None);
        assert_eq!(owners.get(second), Some(0));
    }
}

#[test]
fn fixed_entry_owners_are_shared_by_body_and_guard_under_later_refinements() {
    let control = |role| key(0, role);
    let resource = key(7, 10);
    let guard = key(9, 11);
    let wire = Payload::Wire { schema: 0 };
    let grant = send(control(0), control(1), Payload::Endpoint(resource));
    let grant_guard = send(control(0), control(2), Payload::Endpoint(guard));
    let grants = Source::seq(&grant, &grant_guard);
    let work = send(guard, resource, wire);
    let roll = Source::roll(&work);
    let prefix = Source::seq(&grants, &roll);
    let guard_out = send(control(2), control(3), Payload::Endpoint(guard));
    let notice = send(control(3), control(1), wire);
    let before = Source::seq(&guard_out, &notice);
    let out = send(control(1), control(4), Payload::Endpoint(resource));
    let back = send(control(4), control(1), Payload::Endpoint(resource));
    let excursion = Source::seq(&out, &back);
    let restored_notice = send(control(1), control(3), wire);
    let guard_back = send(control(3), control(2), Payload::Endpoint(guard));
    let after = Source::seq(&restored_notice, &guard_back);
    let departure_and_after = Source::seq(&excursion, &after);
    let suffix = Source::seq(&before, &departure_and_after);
    let complete = Source::seq(&prefix, &suffix);
    let left = send(control(5), control(6), wire);
    let right = send(control(5), control(7), wire);
    let later = Source::route(&left, &right, None);
    let source = Source::seq(&complete, &later);
    let mut facts = Scratch::<16, 16>::new();
    let mut image = ActorImage::<16, 8>::new();
    compile_actor_image_into(&source, &mut facts, &mut image).unwrap();
    let checker = Checker::<16>::validated(&source, &image, &facts);
    let owners = checker.collect_entry_owners((2, 3), &Context::new(&[]));
    assert_eq!(owners.get(resource), Some(1));
    assert_eq!(owners.get(guard), Some(2));
    assert_eq!(owners.get(control(0)), None);
    let cached = Body {
        source: &work,
        start: 2,
        key: resource,
        entry_owners: &owners,
    };
    let uncached = Body {
        entry_owners: &EntryOwners::EMPTY,
        ..cached
    };
    let scope = Scope {
        start: 9,
        split: 10,
        stop: 11,
    };
    for arm in [Arm::Left, Arm::Right] {
        let selections = [Selection { scope, arm }];
        let context = Context::new(&selections);
        for resource in [resource, guard] {
            assert_eq!(
                checker.entry_owner(&cached, resource, &context),
                checker.entry_owner(&uncached, resource, &context),
            );
        }
        let expected =
            checker.guard_covers_departure((&uncached, guard), (2, 1), (3, 5), &mut None, &context);
        assert_eq!(expected, Ok(true));
        assert_eq!(
            checker.guard_covers_departure((&cached, guard), (2, 1), (3, 5), &mut None, &context,),
            expected,
        );
    }
    compare_first_conflict(&checker);
}

#[test]
fn an_unknown_entry_preserves_the_same_choice_and_selected_actor() {
    let control = |role| key(0, role);
    let resource = key(1, 10);
    let carrier = key(2, 11);
    let grant = send(control(0), control(1), Payload::Endpoint(resource));
    let grant_carrier = send(control(0), control(1), Payload::Endpoint(carrier));
    let grants = Source::seq(&grant, &grant_carrier);
    let left_resource = send(control(1), control(2), Payload::Endpoint(resource));
    let left_carrier = send(control(1), control(2), Payload::Endpoint(carrier));
    let left = Source::seq(&left_resource, &left_carrier);
    let right_resource = send(control(1), control(3), Payload::Endpoint(resource));
    let right_carrier = send(control(1), control(3), Payload::Endpoint(carrier));
    let right = Source::seq(&right_resource, &right_carrier);
    let route = Source::route(&left, &right, None);
    let prefix = Source::seq(&grants, &route);
    let work = send(resource, control(5), Payload::Wire { schema: 0 });
    let roll = Source::roll(&work);
    let departure = send(carrier, control(4), Payload::Endpoint(resource));
    let suffix = Source::seq(&roll, &departure);
    let source = Source::seq(&prefix, &suffix);
    let mut facts = Scratch::<16, 16>::new();
    let mut image = ActorImage::<16, 8>::new();
    compile_actor_image_into(&source, &mut facts, &mut image).unwrap();
    let checker = Checker::<16>::validated(&source, &image, &facts);
    let owners = checker.collect_entry_owners((6, 7), &Context::new(&[]));
    assert_eq!(owners.get(resource), None);
    let body = Body {
        source: &work,
        start: 6,
        key: resource,
        entry_owners: &owners,
    };
    let scope = Scope {
        start: 2,
        split: 4,
        stop: 6,
    };
    assert_eq!(
        checker.entry_owner(&body, resource, &Context::new(&[])),
        Err(scope)
    );
    assert_eq!(
        checker.entry_owner(&body, resource, &Context::new(&[])),
        checker.owner(resource, 6, &Context::new(&[])),
    );
    for (arm, actor) in [(Arm::Left, 2), (Arm::Right, 3)] {
        let selections = [Selection { scope, arm }];
        let context = Context::new(&selections);
        assert_eq!(checker.entry_owner(&body, resource, &context), Ok(actor));
        assert_eq!(checker.owner(resource, 6, &context), Ok(actor));
    }
    compare_first_conflict(&checker);
}

#[test]
fn component_collisions_fall_back_and_keep_the_first_reentry_conflict() {
    let control = |role| key(0, role);
    let first = key(1, 10);
    let second = key(u16::MAX, 10);
    let grant_first = send(control(0), control(1), Payload::Endpoint(first));
    let grant_second = send(control(0), control(2), Payload::Endpoint(second));
    let grants = Source::seq(&grant_first, &grant_second);
    let first_work = send(control(3), first, Payload::Wire { schema: 0 });
    let second_work = send(control(4), second, Payload::Wire { schema: 0 });
    let work = Source::par(&first_work, &second_work);
    let roll = Source::roll(&work);
    let prefix = Source::seq(&grants, &roll);
    let first_out = send(control(1), control(5), Payload::Endpoint(first));
    let second_out = send(control(2), control(6), Payload::Endpoint(second));
    let suffix = Source::seq(&first_out, &second_out);
    let source = Source::seq(&prefix, &suffix);
    let mut facts = Scratch::<16, 8>::new();
    let mut image = ActorImage::<8, 0>::new();
    compile_actor_image_into(&source, &mut facts, &mut image).unwrap();
    let checker = Checker::<8>::validated(&source, &image, &facts);
    let owners = checker.collect_entry_owners((2, 4), &Context::new(&[]));
    assert_eq!(owners.get(first), None);
    assert_eq!(owners.get(second), Some(2));
    assert_eq!(checker.conflict_in((0, 6)), Some((2, first)));
    compare_first_conflict(&checker);
}

#[test]
fn cached_and_demand_driven_traversals_agree_across_actor_and_key_boundaries() {
    for component in [0, 7, u16::MAX] {
        let resource = key(component, 250);
        for owner in [0, 1, 127, 255] {
            for holder in [0, 1, 127, 255] {
                if owner == holder {
                    continue;
                }
                for peer in [0, 1, 127, 255] {
                    if peer == owner || peer == holder {
                        continue;
                    }
                    let grant = send(key(0, owner), key(0, holder), Payload::Endpoint(resource));
                    let work = send(resource, key(0, peer), Payload::Wire { schema: 0 });
                    let inner = Source::roll(&work);
                    let roll = Source::roll(&inner);
                    let prefix = Source::seq(&grant, &roll);
                    let out = send(key(0, holder), key(0, peer), Payload::Endpoint(resource));
                    let source = Source::seq(&prefix, &out);
                    let mut facts = Scratch::<8, 3>::new();
                    let mut image = ActorImage::<3, 0>::new();
                    compile_actor_image_into(&source, &mut facts, &mut image).unwrap();
                    let checker = Checker::<3>::validated(&source, &image, &facts);
                    let owners = checker.collect_entry_owners((1, 2), &Context::new(&[]));
                    assert_eq!(owners.get(resource), Some(holder));
                    compare_first_conflict(&checker);
                }
            }
        }
    }
}

#[test]
fn entry_owner_refinement_requires_the_actual_roll_ancestor_selection() {
    let control = |role| key(0, role);
    let resource = key(7, 10);
    let wire = Payload::Wire { schema: 0 };
    let grant = send(control(0), control(1), Payload::Endpoint(resource));
    let left_transfer = send(control(1), control(2), Payload::Endpoint(resource));
    let work = send(resource, control(4), wire);
    let child_left = send(control(5), control(6), wire);
    let child_right = send(control(5), control(7), wire);
    let child = Source::route(&child_left, &child_right, None);
    let body_source = Source::seq(&work, &child);
    let roll = Source::roll(&body_source);
    let departure = send(control(2), control(8), Payload::Endpoint(resource));
    let left_tail = Source::seq(&roll, &departure);
    let left = Source::seq(&left_transfer, &left_tail);
    let right_first = send(control(1), control(5), wire);
    let right_second = send(control(1), control(6), wire);
    let right = Source::seq(&right_first, &right_second);
    let branch = Source::route(&left, &right, None);
    let source = Source::seq(&grant, &branch);
    let mut facts = Scratch::<16, 16>::new();
    let mut image = ActorImage::<16, 8>::new();
    compile_actor_image_into(&source, &mut facts, &mut image).unwrap();
    let checker = Checker::<16>::validated(&source, &image, &facts);
    assert_eq!(source.event_count(), 8);
    let ancestor = Scope {
        start: 1,
        split: 6,
        stop: 8,
    };
    let descendant = Scope {
        start: 3,
        split: 4,
        stop: 5,
    };

    // An arbitrary None -> Right refinement is NOT a law for source-prefix
    // Query: an unselected cut inside the left arm implicitly selects Left.
    let unknown = Context::new(&[]);
    assert!(matches!(
        checker.query.delegated_owner(
            At {
                key: resource,
                cut: 2
            },
            &unknown
        ),
        Evaluation::Atom(Atom::Actor(2)),
    ));
    let inconsistent = unknown.select(Selection {
        scope: ancestor,
        arm: Arm::Right,
    });
    assert!(matches!(
        checker.query.delegated_owner(
            At {
                key: resource,
                cut: 2
            },
            &inconsistent
        ),
        Evaluation::Atom(Atom::Actor(1)),
    ));
    assert_eq!(checker.owner(resource, 2, &unknown), Ok(2));
    assert_eq!(checker.owner(resource, 2, &inconsistent), Ok(1));

    // Actual nested() establishes the enclosing Left selection before the
    // roll's cache is collected. Every later child refinement retains it.
    let mut slots = [None; 16];
    slots[ancestor.split as usize] = Some(Arm::Left);
    let owners = checker.collect_entry_owners((2, 5), &Context::from_source_slots(&slots));
    assert_eq!(owners.get(resource), Some(2));
    let body = Body {
        source: &body_source,
        start: 2,
        key: resource,
        entry_owners: &owners,
    };
    for selected in [None, Some(Arm::Left), Some(Arm::Right), None] {
        slots[descendant.split as usize] = selected;
        assert_eq!(slots[ancestor.split as usize], Some(Arm::Left));
        let path = Context::from_source_slots(&slots);
        assert_eq!(checker.entry_owner(&body, resource, &path), Ok(2));
        assert_eq!(
            checker.entry_owner(&body, resource, &path),
            checker.owner(resource, 2, &path)
        );
    }
    compare_first_conflict(&checker);
}
