use super::*;
use crate::{
    eff::{EffAtom, EventOrigin},
    global::const_dsl::{ReentryMark, ScopeId},
};
#[path = "../../../../../../tests/verification_oracles/participant_validation.rs"]
mod reference;

fn atom(from: u8, to: u8, label: u8) -> EffAtom {
    EffAtom {
        from,
        to,
        label,
        payload: crate::eff::EventPayload::Wire(0),
        origin: EventOrigin::User,
        lane: 0,
    }
}

fn participating_roles<const E: usize>(source: &EffList<E>) -> [u8; 32] {
    route_observer_facts(
        source,
        0,
        source.len(),
        256,
        &mut RouteObserverWork::default(),
    )
    .present
}

fn assert_equivalent<const E: usize>(source: &EffList<E>) -> Option<u8> {
    let summary = CompiledProgramImage::scan_const(source);
    let actual = projection_error_all_roles(&summary, source).map(|e| e as u8);
    let expected =
        reference::reference_projection_error_all_roles(&summary, source).map(|e| e as u8);
    assert_eq!(actual, expected, "full ordered pipeline");
    assert_eq!(
        validate_route_projection_guarantees(&summary, source).map(|e| e as u8),
        reference::reference_route_projection_guarantees(&summary, source).map(|e| e as u8),
        "ordered route stages, independently of earlier validation errors"
    );
    let mask = participating_roles(source);
    for role in 0..=255usize {
        let marked = mask[role / 8] & (1u8 << (role % 8)) != 0;
        let occurs = (0..source.len()).any(|i| {
            let event = source.atom_at(i);
            event.from == role as u8 || event.to == role as u8
        });
        assert_eq!(marked, occurs, "role {role}");
    }
    let markers = source.scope_markers();
    for index in 0..markers.len() {
        let marker = markers.at(index);
        if !marker.event.is_primary_enter()
            || !matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
        {
            continue;
        }
        let [(a, b), (c, d)] = route_arm_ranges_from_first_enter(markers, index);
        let left = route_observer_facts(
            source,
            a,
            b,
            participating_role_count(source, &mut RouteObserverWork::default()),
            &mut RouteObserverWork::default(),
        );
        let right = route_observer_facts(
            source,
            c,
            d,
            participating_role_count(source, &mut RouteObserverWork::default()),
            &mut RouteObserverWork::default(),
        );
        for role in 0..=255usize {
            let bit = 1u8 << (role % 8);
            let word = role / 8;
            let from_masks = (left.present[word] ^ right.present[word]
                | left.outbound[word]
                | right.outbound[word])
                & bit
                == 0;
            let from_walk = local_route_observer_paths_mergeable(source, a, b, c, d, role as u8);
            assert_eq!(from_masks, from_walk, "scope={index} role={role}");
            for controller in [0, role as u8, 255] {
                assert_eq!(
                    role as u8 == controller || from_masks,
                    route_role_has_branch_knowledge(role as u8, controller, from_walk),
                );
            }
        }
    }
    actual
}

fn one_route(left: &[(u8, u8, u8)], right: &[(u8, u8, u8)], resolver: bool) -> EffList<40> {
    let mut source = EffList::new_partitioned(left.len() + right.len(), 4, usize::from(resolver));
    for &(from, to, label) in left.iter().chain(right) {
        source.push_event_mut(atom(from, to, label));
    }
    source.push_route_scope_mut(
        ScopeId::route(0),
        0,
        left.len(),
        left.len() + right.len(),
        ReentryMark::SinglePass,
    );
    if resolver {
        source.push_route_resolver_mut(ScopeId::route(0), 0);
    }
    source
}

#[test]
fn participant_mask_covers_receiver_only_255_and_sparse_holes() {
    let source = one_route(&[(0, 255, 1)], &[(0, 255, 2)], false);
    assert_eq!(assert_equivalent(&source), None);
    assert_eq!(
        CompiledProgramImage::scan_const(&source).compiled_program_role_count(),
        256
    );
    let mask = participating_roles(&source);
    assert_eq!(mask[0], 1);
    assert_eq!(mask[31], 128);
    assert!(mask[1..31].iter().all(|byte| *byte == 0));
    let invalid = one_route(&[(0, 255, 1)], &[(0, 1, 2)], false);
    assert_eq!(
        assert_equivalent(&invalid),
        Some(ProgramSourceError::ProjectionRouteUnprojectable as u8)
    );
}

#[test]
fn participant_mask_preserves_self_sends_duplicates_and_controller_errors() {
    for resolver in [false, true] {
        for role in [0, 1, 7, 8, 15, 16, 24, 25, 63, 64, 127, 128, 254, 255] {
            let source = one_route(
                &[(role, role, 3), (role, role, 3)],
                &[(role, role, 3), (role, role, 3)],
                resolver,
            );
            assert_equivalent(&source);
            let mismatch = one_route(
                &[(role, role, 1)],
                &[(role.wrapping_add(1), role, 2)],
                resolver,
            );
            assert_equivalent(&mismatch);
        }
    }
}

#[test]
fn participant_mask_dense_all_256_roles_and_byte_boundaries() {
    let mut source = EffList::<1530>::new_partitioned(510, 1020, 0);
    for role in 1..=255u8 {
        source.push_event_mut(atom(0, role, 1));
        source.push_event_mut(atom(0, role, 2));
    }
    for index in 0..255 {
        source.push_route_scope_mut(
            ScopeId::route(index as u16),
            index * 2,
            index * 2 + 1,
            index * 2 + 2,
            ReentryMark::SinglePass,
        );
    }
    assert_eq!(participating_roles(&source), [255u8; 32]);
    assert_eq!(assert_equivalent(&source), None);
}

#[test]
fn participant_mask_differential_generated_valid_and_malformed_graphs() {
    let roles = [0u8, 1, 7, 8, 24, 25, 63, 64, 127, 128, 254, 255];
    let mut seed = 0x4350_4c45u32;
    let mut accepted = 0;
    let mut rejected = 0;
    for sample in 0..2048usize {
        let mut endpoints = [(0u8, 0u8, 0u8); 8];
        for (index, event) in endpoints.iter_mut().enumerate() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let from = roles[((seed >> 16) as usize) % roles.len()];
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let to = roles[((seed >> 16) as usize) % roles.len()];
            *event = (from, to, if sample % 7 == 0 { 0 } else { index as u8 });
        }
        // Include guaranteed accepting sparse routes, then missing receivers,
        // receiver-led followups, controller mismatches, and selector duplicates.
        if sample % 4 == 0 {
            let from = roles[sample % roles.len()];
            let to = roles[(sample + 1) % roles.len()];
            for event in &mut endpoints {
                event.0 = from;
                event.1 = to;
            }
        }
        let source = one_route(&endpoints[..4], &endpoints[4..], sample % 2 == 0);
        if assert_equivalent(&source).is_none() {
            accepted += 1;
        } else {
            rejected += 1;
        }
    }
    assert!(
        accepted > 0 && rejected > 0,
        "nonvacuity: accepted={accepted} rejected={rejected}"
    );
}

#[test]
fn participant_mask_preserves_nested_route_and_earlier_stage_errors() {
    use crate::g::{Msg, Par, ProgramSourceData, Roll, Route, Send, Seq};
    type Missing =
        Route<Seq<Send<0, 255, Msg<1, ()>>, Send<255, 24, Msg<2, ()>>>, Send<0, 255, Msg<3, ()>>>;
    type Controller = Route<Send<0, 255, Msg<1, ()>>, Send<24, 255, Msg<2, ()>>>;
    type Nested = Route<
        Route<Send<24, 255, Msg<1, ()>>, Send<24, 255, Msg<2, ()>>>,
        Send<24, 255, Msg<3, ()>>,
    >;
    type Parallel = Par<Send<24, 255, Msg<1, ()>>, Send<24, 255, Msg<1, ()>>>;
    type Reentry = Roll<Route<Send<24, 255, Msg<1, ()>>, Send<24, 255, Msg<2, ()>>>>;
    assert_equivalent(ProgramSourceData::<40>::lower::<Missing>().eff_list());
    assert_equivalent(ProgramSourceData::<40>::lower::<Controller>().eff_list());
    assert_equivalent(ProgramSourceData::<40>::lower::<Nested>().eff_list());
    assert_equivalent(ProgramSourceData::<40>::lower::<Parallel>().eff_list());
    assert_equivalent(ProgramSourceData::<40>::lower::<Reentry>().eff_list());
}

#[test]
fn observer_masks_keep_first_receipts_before_later_sends_and_self_sends() {
    let source = one_route(
        &[(0, 255, 1), (255, 24, 2), (24, 24, 3), (24, 0, 4)],
        &[(0, 255, 5), (255, 24, 6), (24, 24, 7), (24, 0, 8)],
        false,
    );
    assert_eq!(assert_equivalent(&source), None);
    let facts = route_observer_facts(&source, 0, 4, 256, &mut RouteObserverWork::default());
    assert_eq!(facts.outbound[0], 1);
    assert!(facts.outbound[1..].iter().all(|byte| *byte == 0));

    // Sender priority makes a first self-send outbound, even though the role
    // also occurs as its own receiver.
    let self_first = one_route(
        &[(0, 255, 1), (24, 24, 2), (255, 24, 3)],
        &[(0, 255, 4), (24, 24, 5), (255, 24, 6)],
        false,
    );
    assert_eq!(
        assert_equivalent(&self_first),
        Some(ProgramSourceError::ProjectionRouteUnprojectable as u8)
    );
}

#[test]
fn route_absence_ignores_prefix_and_suffix_participants_but_keeps_one_arm_observers() {
    let mut source = EffList::<14>::new_partitioned(10, 4, 0);
    for (from, to, label) in [
        (24, 25, 0),
        (25, 24, 1),
        (0, 255, 2),
        (255, 0, 3),
        (0, 255, 4),
        (255, 0, 5),
        (63, 64, 6),
        (64, 63, 7),
        (127, 128, 8),
        (128, 127, 9),
    ] {
        source.push_event_mut(atom(from, to, label));
    }
    source.push_route_scope_mut(ScopeId::route(0), 2, 4, 6, ReentryMark::SinglePass);
    assert_eq!(assert_equivalent(&source), None);
    let mut invalid = EffList::<14>::new_partitioned(10, 4, 0);
    for event in 0..source.len() {
        invalid.push_event_mut(if event == 5 {
            atom(255, 24, 5)
        } else {
            source.atom_at(event)
        });
    }
    invalid.push_route_scope_mut(ScopeId::route(0), 2, 4, 6, ReentryMark::SinglePass);
    assert_eq!(
        assert_equivalent(&invalid),
        Some(ProgramSourceError::ReceiveLaneCausalityConflict as u8)
    );
    // The preceding role-24 receive also triggers the existing earlier
    // causality error. Independently verify the one-arm observer rejection.
    let summary = CompiledProgramImage::scan_const(&invalid);
    assert_eq!(
        validate_route_projection_guarantees(&summary, &invalid).map(|error| error as u8),
        Some(ProgramSourceError::ProjectionRouteUnprojectable as u8)
    );
}

#[derive(Default, Debug)]
struct PreviousObserverWork {
    mask_event_visits: usize,
    role_visits: usize,
    observer_calls: usize,
    observer_event_visits: usize,
}

// The d226aa3 global-mask route loop, retained only for differential cost
// measurement. The original observer function remains the decision oracle.
fn previous_global_mask_route_error<const E: usize>(
    summary: &CompiledProgramImage,
    source: &EffList<E>,
    mut work: Option<&mut PreviousObserverWork>,
) -> Option<ProgramSourceError> {
    let mut participants = [0u8; 32];
    for index in 0..source.len() {
        let event = source.atom_at(index);
        participants[event.from as usize / 8] |= 1 << (event.from % 8);
        participants[event.to as usize / 8] |= 1 << (event.to % 8);
        if let Some(work) = work.as_deref_mut() {
            work.mask_event_visits += 1;
        }
    }
    let markers = source.scope_markers();
    for index in 0..markers.len() {
        let marker = markers.at(index);
        if !marker.event.is_primary_enter()
            || !matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
        {
            continue;
        }
        let controller = match route_controller_and_selectors(source, index, None) {
            Ok(controller) => controller,
            Err(error) => return Some(error),
        };
        let [(a, b), (c, d)] = route_arm_ranges_from_first_enter(markers, index);
        for role in 0..summary.compiled_program_role_count() {
            if let Some(work) = work.as_deref_mut() {
                work.role_visits += 1;
            }
            if participants[role / 8] & (1 << (role % 8)) == 0 {
                continue;
            }
            let observer = local_route_observer_paths_mergeable(source, a, b, c, d, role as u8);
            if let Some(work) = work.as_deref_mut() {
                work.observer_calls += 1;
                // The arm intervals are disjoint, so one first-selector search
                // per arm is exact. Count every read position, including absence.
                for (start, end) in [(a, b), (c, d)] {
                    for event in start..end {
                        work.observer_event_visits += 1;
                        let atom = source.atom_at(event);
                        if atom.from == role as u8 || atom.to == role as u8 {
                            break;
                        }
                    }
                }
            }
            if !route_role_has_branch_knowledge(role as u8, controller, observer) {
                return Some(ProgramSourceError::ProjectionRouteUnprojectable);
            }
        }
    }
    None
}

#[test]
fn route_observer_work_includes_mask_builds_and_eliminates_repeated_arm_walks() {
    let mut source = EffList::<1530>::new_partitioned(510, 1020, 0);
    for role in 1..=255u8 {
        source.push_event_mut(atom(0, role, 1));
        source.push_event_mut(atom(0, role, 2));
    }
    for index in 0..255 {
        source.push_route_scope_mut(
            ScopeId::route(index as u16),
            index * 2,
            index * 2 + 1,
            index * 2 + 2,
            ReentryMark::SinglePass,
        );
    }
    let summary = CompiledProgramImage::scan_const(&source);
    let mut previous = PreviousObserverWork::default();
    let mut current = RouteObserverWork::default();
    assert!(previous_global_mask_route_error(&summary, &source, Some(&mut previous)).is_none());
    assert!(route_projection_error(&summary, &source, &mut current).is_none());
    assert_eq!(previous.mask_event_visits, 510);
    assert_eq!(previous.role_visits, 255 * 256);
    assert_eq!(previous.observer_calls, 255 * 256);
    assert_eq!(previous.observer_event_visits, 255 * 256 * 2);
    assert_eq!(current.census_event_visits, 510);
    assert_eq!(current.event_visits, 510);
    assert_eq!(current.word_visits, 255 * 32);
    assert!(
        current.census_event_visits + current.event_visits + current.word_visits
            < (previous.mask_event_visits + previous.observer_event_visits) / 10
    );
    std::println!("route observer work: previous={previous:?}, current={current:?}");

    // Actual validators, including all mask construction. Report wall time;
    // the deterministic work counts above provide the non-flaky gate.
    let repetitions = 50;
    let before = std::time::Instant::now();
    for _ in 0..repetitions {
        assert!(
            previous_global_mask_route_error(
                core::hint::black_box(&summary),
                core::hint::black_box(&source),
                None,
            )
            .is_none()
        );
    }
    let previous_time = before.elapsed();
    let before = std::time::Instant::now();
    for _ in 0..repetitions {
        assert!(
            validate_route_projection_guarantees(
                core::hint::black_box(&summary),
                core::hint::black_box(&source),
            )
            .is_none()
        );
    }
    std::println!(
        "route observer time ({repetitions} iterations): previous={previous_time:?}, current={:?}",
        before.elapsed(),
    );
}

#[test]
fn saturated_observer_masks_do_not_rescan_deep_two_role_route_tails() {
    const DEPTH: usize = 257;
    const EVENTS: usize = DEPTH + 1;
    const CAPACITY: usize = EVENTS + DEPTH * 5;
    let mut source = EffList::<CAPACITY>::new_partitioned(EVENTS, DEPTH * 4, DEPTH);
    for label in 0..EVENTS {
        source.push_event_mut(atom(0, 1, label as u8));
    }
    for ordinal in 0..DEPTH {
        let split = DEPTH - ordinal;
        let scope = ScopeId::route(ordinal as u16);
        source.push_route_scope_mut(scope, 0, split, split + 1, ReentryMark::SinglePass);
        source.push_route_resolver_mut(scope, ordinal as u16);
    }
    let summary = CompiledProgramImage::scan_const(&source);
    let mut previous = PreviousObserverWork::default();
    let mut current = RouteObserverWork::default();
    assert!(previous_global_mask_route_error(&summary, &source, Some(&mut previous)).is_none());
    assert!(route_projection_error(&summary, &source, &mut current).is_none());
    assert_eq!(current.census_event_visits, EVENTS);
    assert_eq!(current.event_visits, DEPTH * 2);
    assert_eq!(current.word_visits, DEPTH);
    assert_eq!(previous.mask_event_visits, EVENTS);
    assert_eq!(previous.observer_event_visits, DEPTH * 4);
    assert!(current.event_visits + current.word_visits <= previous.observer_event_visits);
    // A complete arm scan would visit 33,410 events in this fixture. The
    // saturating collector visits exactly one event in each of its 514 arms.
    std::println!("nested route observer work: previous={previous:?}, current={current:?}");
    let repetitions = 50;
    let before = std::time::Instant::now();
    for _ in 0..repetitions {
        assert!(
            previous_global_mask_route_error(
                core::hint::black_box(&summary),
                core::hint::black_box(&source),
                None,
            )
            .is_none()
        );
    }
    let previous_time = before.elapsed();
    let before = std::time::Instant::now();
    for _ in 0..repetitions {
        assert!(
            validate_route_projection_guarantees(
                core::hint::black_box(&summary),
                core::hint::black_box(&source),
            )
            .is_none()
        );
    }
    std::println!(
        "nested route observer time ({repetitions} iterations): previous={previous_time:?}, current={:?}",
        before.elapsed(),
    );
}

#[test]
fn route_free_sources_do_not_build_unused_observer_census() {
    let mut source = EffList::<8>::new_partitioned(8, 0, 0);
    for role in 0..8 {
        source.push_event_mut(atom(role, role + 1, role));
    }
    let summary = CompiledProgramImage::scan_const(&source);
    let mut previous = PreviousObserverWork::default();
    let mut current = RouteObserverWork::default();
    assert!(previous_global_mask_route_error(&summary, &source, Some(&mut previous)).is_none());
    assert!(route_projection_error(&summary, &source, &mut current).is_none());
    assert_eq!(previous.mask_event_visits, 8);
    assert_eq!(current.census_event_visits, 0);
    assert_eq!(current.event_visits, 0);
    assert_eq!(current.word_visits, 0);
}

#[test]
fn rejected_early_observer_with_long_tails_keeps_its_verdict_and_reports_scan_cost() {
    const ARM: usize = 256;
    const EVENTS: usize = ARM * 2 + 1;
    for bad_in_left in [true, false] {
        let mut source = EffList::<{ EVENTS + 4 }>::new_partitioned(EVENTS, 4, 0);
        for arm in 0..2 {
            source.push_event_mut(atom(2, 1, (arm + 1) as u8));
            if bad_in_left || arm == 1 {
                source.push_event_mut(atom(0, 0, 3));
            } else {
                source.push_event_mut(atom(2, 0, 3));
            }
            for _ in 2..ARM {
                source.push_event_mut(atom(2, 1, 4));
            }
        }
        // A participant outside the route prevents either arm from saturating.
        source.push_event_mut(atom(2, 255, 5));
        source.push_route_scope_mut(ScopeId::route(0), 0, ARM, ARM * 2, ReentryMark::SinglePass);
        let summary = CompiledProgramImage::scan_const(&source);
        let mut previous = PreviousObserverWork::default();
        let mut current = RouteObserverWork::default();
        let old = previous_global_mask_route_error(&summary, &source, Some(&mut previous));
        let new = route_projection_error(&summary, &source, &mut current);
        assert!(matches!(
            old,
            Some(ProgramSourceError::ProjectionRouteUnprojectable)
        ));
        assert_eq!(old.map(|error| error as u8), new.map(|error| error as u8));
        assert_eq!(previous.mask_event_visits, EVENTS);
        assert_eq!(previous.observer_event_visits, 4);
        assert_eq!(current.census_event_visits, EVENTS);
        assert_eq!(current.event_visits, if bad_in_left { 3 } else { 4 });
        assert_eq!(current.word_visits, 0);
        std::println!(
            "rejected long-tail observer work (bad_in_left={bad_in_left}): previous={previous:?}, current={current:?}"
        );
    }
}

#[test]
fn source_summary_enforces_the_inbound_identity_boundary_before_observer_masks() {
    // The real compact boundary requires a large exact-capacity source. Keep
    // its test construction off the ordinary test thread's small stack.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            const CAPACITY: usize = u16::MAX as usize + 5;
            for count in [u16::MAX as usize, u16::MAX as usize + 1] {
                let mut source =
                    std::boxed::Box::new(EffList::<CAPACITY>::new_partitioned(count, 4, 0));
                for event in 0..count {
                    source.push_event_mut(atom(0, 255, event as u8));
                }
                if count == u16::MAX as usize {
                    source.push_route_scope_mut(
                        ScopeId::route(0),
                        count - 2,
                        count - 1,
                        count,
                        ReentryMark::SinglePass,
                    );
                    let summary = CompiledProgramImage::scan_const(&source);
                    assert!(previous_global_mask_route_error(&summary, &source, None).is_none());
                    assert!(validate_route_projection_guarantees(&summary, &source).is_none());
                    assert!(local_route_observer_paths_mergeable(
                        &source,
                        count - 2,
                        count - 1,
                        count - 1,
                        count,
                        255,
                    ));
                } else {
                    assert!(
                        std::panic::catch_unwind(|| { CompiledProgramImage::scan_const(&source) })
                            .is_err()
                    );
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
}
