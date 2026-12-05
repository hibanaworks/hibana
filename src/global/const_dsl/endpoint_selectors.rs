mod branch_paths;
use branch_paths::BranchPaths;

use super::{
    EffList, ScopeKind, ScopeMarkerView, eff,
    scope_ranges::{
        parallel_arm_ranges_from_enter, parallel_enter_at, roll_body_range_from_enter,
        route_arm_ranges_from_first_enter, route_enter_at,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct EndpointSelector(u64);

impl EndpointSelector {
    const OUTBOUND: u64 = 0;
    const INBOUND_EVIDENCE: u64 = 1;
    const KIND_SHIFT: u32 = 56;

    const fn outbound(atom: eff::EffAtom) -> Self {
        Self(
            (Self::OUTBOUND << Self::KIND_SHIFT)
                | ((atom.from as u64) << 48)
                | ((atom.label as u64) << 40)
                | atom.payload.selector_bits(),
        )
    }

    const fn inbound_evidence(atom_idx: usize) -> Option<Self> {
        if atom_idx >= crate::eff::meta::COMPACT_EVENT_IDENTITY_CAPACITY {
            None
        } else {
            // The descriptor and wire header use this same source position.
            Some(Self(
                (Self::INBOUND_EVIDENCE << Self::KIND_SHIFT) | atom_idx as u64,
            ))
        }
    }

    const fn is_inbound_evidence(self) -> bool {
        (self.0 >> Self::KIND_SHIFT) == Self::INBOUND_EVIDENCE
    }

    const fn is_outbound(self) -> bool {
        (self.0 >> Self::KIND_SHIFT) == Self::OUTBOUND
    }

    const fn same(self, other: Self) -> bool {
        self.0 == other.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ObserverPathDecision {
    Continue,
    Accept,
    Reject,
}

const fn observer_path_decision(
    left: Option<EndpointSelector>,
    right: Option<EndpointSelector>,
) -> ObserverPathDecision {
    match (left, right) {
        (Some(selector), Some(other)) => {
            if selector.is_inbound_evidence() && other.is_inbound_evidence() {
                if selector.same(other) {
                    ObserverPathDecision::Continue
                } else {
                    ObserverPathDecision::Accept
                }
            } else {
                ObserverPathDecision::Reject
            }
        }
        (None, None) => ObserverPathDecision::Accept,
        (Some(_), None) | (None, Some(_)) => ObserverPathDecision::Reject,
    }
}

pub(crate) const fn validate_parallel_endpoint_selectors<const E: usize>(
    eff_list: &EffList<E>,
) -> bool {
    // Decode each event once, rather than decoding both sides of every pair.
    let mut outbound = [0u64; E];
    let mut destinations = [[0u8; 2]; E];
    let mut event = 0;
    while event < eff_list.len() {
        let atom = eff_list.atom_at(event);
        outbound[event] = EndpointSelector::outbound(atom).0;
        destinations[event] = [atom.to, atom.lane];
        event += 1;
    }
    let sorted = sorted_selector_events(&outbound, eff_list.len());
    let markers = eff_list.scope_markers();
    let mut idx = 0usize;
    while idx < markers.len() {
        let marker = markers.at(idx);
        if marker.event.is_primary_enter()
            && matches!(marker.scope_id.kind(), Some(ScopeKind::Parallel))
        {
            let Some(arms) = parallel_arm_ranges_from_enter(markers, idx) else {
                return false;
            };
            if parallel_endpoint_selector_conflicts(
                &outbound,
                &destinations,
                &sorted,
                eff_list.len(),
                arms,
            ) {
                return false;
            }
        }
        idx += 1;
    }
    true
}

// A role can restart a roll only at a local head. Inbound heads carry exact
// occurrence evidence; outbound heads expose (role, label, payload kind).
// A later receive does not retire an elastic roll, so compare its outbound
// heads with every compatible continuation, including after a parallel join.
pub(crate) const fn roll_reentry_endpoint_conflict<const E: usize>(
    eff_list: &EffList<E>,
    actors: Option<&[crate::g::ActorPair]>,
) -> Option<(usize, usize)> {
    if let Some(actors) = actors {
        assert!(actors.len() == eff_list.len());
    }
    let markers = eff_list.scope_markers();
    let mut marker_idx = 0;
    while marker_idx < markers.len()
        && !matches!(
            markers.at(marker_idx).scope_id.kind(),
            Some(ScopeKind::Roll)
        )
    {
        marker_idx += 1;
    }
    if marker_idx == markers.len() {
        return None;
    }
    let paths = BranchPaths::<E>::new(markers);
    let mut outbound = [0u64; E];
    let mut event = 0;
    while event < eff_list.len() {
        let atom = eff_list.atom_at(event);
        outbound[event] = EndpointSelector::outbound(atom).0;
        event += 1;
    }
    let sorted = sorted_selector_events(&outbound, eff_list.len());
    let mut idx = 0usize;
    while idx < markers.len() {
        let marker = markers.at(idx);
        if marker.event.is_primary_enter()
            && matches!(marker.scope_id.kind(), Some(ScopeKind::Roll))
        {
            let Some((body_start, body_end)) = roll_body_range_from_enter(markers, idx) else {
                crate::invariant();
            };
            let mut head = body_start;
            while head < body_end {
                if outbound_roll_head(eff_list, actors, &paths, body_start, head) {
                    let key = outbound[head];
                    let mut low = selector_lower_bound(
                        &outbound,
                        sorted.split_at(eff_list.len()).0,
                        (key, body_end),
                    );
                    while low < eff_list.len() && outbound[sorted[low]] == key {
                        let later = sorted[low];
                        if paths.separation(head, later).is_none() {
                            return Some((head, later));
                        }
                        low += 1;
                    }
                }
                head += 1;
            }
        }
        idx += 1;
    }
    None
}

const fn outbound_roll_head<const E: usize>(
    eff_list: &EffList<E>,
    actors: Option<&[crate::g::ActorPair]>,
    paths: &BranchPaths<E>,
    start: usize,
    candidate: usize,
) -> bool {
    let owner = match actors {
        Some(actors) => actors[candidate].sender.0,
        None => eff_list.atom_at(candidate).from as u16,
    };
    // A nearby sequential predecessor usually settles this query. Inspect
    // nearest occurrences first; the condition still ranges over the complete
    // prefix when every earlier action is in another choice or parallel arm.
    let mut conditional_guard = false;
    let mut prior = candidate;
    while prior > start {
        prior -= 1;
        let [sender, receiver] = match actors {
            Some(actors) => [actors[prior].sender.0, actors[prior].receiver.0],
            None => {
                let atom = eff_list.atom_at(prior);
                [atom.from as u16, atom.to as u16]
            }
        };
        // Equal canonical references denote the same actor on this visit.
        // Acquisition through another logical view is still a predecessor.
        // A step in an optional arm cannot guard a head after that choice.
        if (sender == owner || receiver == owner) && paths.separation(prior, candidate).is_none() {
            if paths.precedes_on_every_path(prior, candidate) {
                return false;
            }
            conditional_guard = true;
        }
    }
    if !conditional_guard {
        return true;
    }
    let mut guarded_arms = [0; E];
    prior = candidate;
    while prior > start {
        prior -= 1;
        let [sender, receiver] = match actors {
            Some(actors) => [actors[prior].sender.0, actors[prior].receiver.0],
            None => {
                let atom = eff_list.atom_at(prior);
                [atom.from as u16, atom.to as u16]
            }
        };
        if (sender == owner || receiver == owner) && paths.separation(prior, candidate).is_none() {
            paths.record_guard(&mut guarded_arms, prior);
        }
    }
    !paths.guards_every_path(&mut guarded_arms, candidate)
}

// Still contains the exact source ordinal for every operation. In a stable
// sort, keys that compare equal retain increasing source ordinals.
const fn sorted_selector_events<const E: usize>(keys: &[u64; E], len: usize) -> [usize; E] {
    let mut order = [0usize; E];
    let mut scratch = [0usize; E];
    let mut count = 0;
    let mut changed_bits = 0;
    while count < len {
        order[count] = count;
        changed_bits |= keys[count] ^ keys[0];
        count += 1;
    }
    let mut shift = 0;
    let mut in_scratch = false;
    while changed_bits != 0 {
        if changed_bits & 255 != 0 {
            if in_scratch {
                selector_digit(keys, &scratch, &mut order, len, shift);
            } else {
                selector_digit(keys, &order, &mut scratch, len, shift);
            }
            in_scratch = !in_scratch;
        }
        shift += 8;
        changed_bits >>= 8;
    }
    if in_scratch { scratch } else { order }
}

const fn selector_digit<const E: usize>(
    keys: &[u64; E],
    input: &[usize; E],
    output: &mut [usize; E],
    len: usize,
    shift: u32,
) {
    let mut offsets = [0usize; 256];
    let mut high = 0;
    let mut i = 0;
    while i < len {
        let bucket = ((keys[input[i]] >> shift) & 255) as usize;
        offsets[bucket] += 1;
        if high < bucket {
            high = bucket;
        }
        i += 1;
    }
    let mut start = 0;
    let mut bucket = 0;
    while bucket <= high {
        let size = offsets[bucket];
        offsets[bucket] = start;
        start += size;
        bucket += 1;
    }
    i = 0;
    while i < len {
        let event = input[i];
        let digit = ((keys[event] >> shift) & 255) as usize;
        output[offsets[digit]] = event;
        offsets[digit] += 1;
        i += 1;
    }
}

const fn selector_lower_bound(keys: &[u64], order: &[usize], target: (u64, usize)) -> usize {
    let (key, floor) = target;
    let mut low = 0;
    let mut high = order.len();
    while low < high {
        let mid = low + (high - low) / 2;
        let event = order[mid];
        let actual = keys[event];
        if actual < key || (actual == key && event < floor) {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low
}

const fn parallel_endpoint_selector_conflicts<const E: usize>(
    outbound: &[u64; E],
    destinations: &[[u8; 2]; E],
    sorted: &[usize; E],
    len: usize,
    (left_start, left_end, right_start, right_end): (usize, usize, usize, usize),
) -> bool {
    // Identical inbound evidence can only occur in the ranges' intersection.
    let first = if left_start > right_start {
        left_start
    } else {
        right_start
    };
    if first < left_end
        && first < right_end
        && first < len
        && first < crate::eff::meta::COMPACT_EVENT_IDENTITY_CAPACITY
    {
        return true;
    }
    let mut left = left_start;
    while left < left_end && left < len {
        let key = outbound[left];
        let mut low = selector_lower_bound(outbound, sorted.split_at(len).0, (key, right_start));
        while low < len {
            let event = sorted[low];
            if outbound[event] != key || event >= right_end {
                break;
            }
            let [left_role, left_lane] = destinations[left];
            let [right_role, right_lane] = destinations[event];
            // Repeated contracts for the same logical destination can
            // be used in disjoint borrowed lanes. The send preview must
            // still refuse any unsplit view covering both occurrences.
            if left_role != right_role || left_lane == right_lane {
                return true;
            }
            low += 1;
        }
        left += 1;
    }
    false
}

#[cfg(test)]
const fn range_contains_endpoint_selector<const E: usize>(
    eff_list: &EffList<E>,
    start: usize,
    end: usize,
    target: EndpointSelector,
) -> bool {
    // Inbound evidence is the unique event index, so membership is exact
    // without scanning unrelated events or comparing their payloads.
    if target.is_inbound_evidence() {
        let index = (target.0 & ((1u64 << EndpointSelector::KIND_SHIFT) - 1)) as usize;
        return index >= start && index < end && index < eff_list.len();
    }
    let mut idx = start;
    while idx < end && idx < eff_list.len() {
        if atom_matches_selector(idx, eff_list.atom_at(idx), target) {
            return true;
        }
        idx += 1;
    }
    false
}

pub(crate) const fn first_visible_endpoint_selector_conflicts_from_markers<const E: usize>(
    eff_list: &EffList<E>,
    left_start: usize,
    left_end: usize,
    right_start: usize,
    right_end: usize,
    left_marker_floor: usize,
    right_marker_floor: usize,
) -> bool {
    let markers = eff_list.scope_markers();
    if left_start >= left_end || left_start >= eff_list.len() {
        return false;
    }
    if let Some(route_enter) = route_enter_at(markers, left_start, left_end, left_marker_floor) {
        let [(arm0_start, arm0_end), (arm1_start, arm1_end)] =
            route_arm_ranges_from_first_enter(markers, route_enter);
        return first_visible_endpoint_selector_conflicts_from_markers(
            eff_list,
            arm0_start,
            arm0_end,
            right_start,
            right_end,
            route_enter + 1,
            right_marker_floor,
        ) || first_visible_endpoint_selector_conflicts_from_markers(
            eff_list,
            arm1_start,
            arm1_end,
            right_start,
            right_end,
            route_enter + 1,
            right_marker_floor,
        );
    }
    if let Some(par_enter) = parallel_enter_at(markers, left_start, left_end, left_marker_floor) {
        let Some((arm0_start, arm0_end, arm1_start, arm1_end)) =
            parallel_arm_ranges_from_enter(markers, par_enter)
        else {
            return true;
        };
        return first_visible_endpoint_selector_conflicts_from_markers(
            eff_list,
            arm0_start,
            arm0_end,
            right_start,
            right_end,
            par_enter + 1,
            right_marker_floor,
        ) || first_visible_endpoint_selector_conflicts_from_markers(
            eff_list,
            arm1_start,
            arm1_end,
            right_start,
            right_end,
            par_enter + 1,
            right_marker_floor,
        );
    }

    first_visible_endpoint_matches_atom(
        markers,
        eff_list,
        right_start,
        right_end,
        left_start,
        eff_list.atom_at(left_start),
        right_marker_floor,
    )
}

const fn first_visible_endpoint_matches_atom<const E: usize>(
    markers: ScopeMarkerView<'_>,
    eff_list: &EffList<E>,
    start: usize,
    end: usize,
    atom_idx: usize,
    atom: eff::EffAtom,
    marker_floor: usize,
) -> bool {
    if first_visible_endpoint_matches(
        markers,
        eff_list,
        start,
        end,
        EndpointSelector::outbound(atom),
        marker_floor,
    ) {
        return true;
    }
    match inbound_selector_at(atom_idx) {
        Some(selector) => {
            first_visible_endpoint_matches(markers, eff_list, start, end, selector, marker_floor)
        }
        None => false,
    }
}

const fn first_visible_endpoint_matches<const E: usize>(
    markers: ScopeMarkerView<'_>,
    eff_list: &EffList<E>,
    start: usize,
    end: usize,
    target: EndpointSelector,
    marker_floor: usize,
) -> bool {
    if start >= end || start >= eff_list.len() {
        return false;
    }
    // Every recursive branch remains inside this event range. A distinct
    // inbound event cannot match any endpoint in it.
    if target.is_inbound_evidence() {
        let index = (target.0 & ((1u64 << EndpointSelector::KIND_SHIFT) - 1)) as usize;
        if index < start || index >= end {
            return false;
        }
    }
    if let Some(route_enter) = route_enter_at(markers, start, end, marker_floor) {
        let [(arm0_start, arm0_end), (arm1_start, arm1_end)] =
            route_arm_ranges_from_first_enter(markers, route_enter);
        return first_visible_endpoint_matches(
            markers,
            eff_list,
            arm0_start,
            arm0_end,
            target,
            route_enter + 1,
        ) || first_visible_endpoint_matches(
            markers,
            eff_list,
            arm1_start,
            arm1_end,
            target,
            route_enter + 1,
        );
    }
    if let Some(par_enter) = parallel_enter_at(markers, start, end, marker_floor) {
        let Some((arm0_start, arm0_end, arm1_start, arm1_end)) =
            parallel_arm_ranges_from_enter(markers, par_enter)
        else {
            return true;
        };
        return first_visible_endpoint_matches(
            markers,
            eff_list,
            arm0_start,
            arm0_end,
            target,
            par_enter + 1,
        ) || first_visible_endpoint_matches(
            markers,
            eff_list,
            arm1_start,
            arm1_end,
            target,
            par_enter + 1,
        );
    }

    atom_matches_selector(start, eff_list.atom_at(start), target)
}

pub(crate) const fn local_route_observer_paths_mergeable<const E: usize>(
    eff_list: &EffList<E>,
    left_start: usize,
    left_end: usize,
    right_start: usize,
    right_end: usize,
    role: u8,
) -> bool {
    let mut left_idx = left_start;
    let mut right_idx = right_start;
    loop {
        let left = next_local_endpoint_selector(eff_list, &mut left_idx, left_end, role);
        let right = next_local_endpoint_selector(eff_list, &mut right_idx, right_end, role);
        match observer_path_decision(left, right) {
            ObserverPathDecision::Continue => {}
            ObserverPathDecision::Accept => return true,
            ObserverPathDecision::Reject => return false,
        }
    }
}

const fn next_local_endpoint_selector<const E: usize>(
    eff_list: &EffList<E>,
    idx: &mut usize,
    end: usize,
    role: u8,
) -> Option<EndpointSelector> {
    while *idx < end && *idx < eff_list.len() {
        let atom = eff_list.atom_at(*idx);
        let selector = if atom.from == role {
            Some(EndpointSelector::outbound(atom))
        } else if atom.to == role {
            inbound_selector_at(*idx)
        } else {
            None
        };
        if let Some(selector) = selector {
            *idx += 1;
            return Some(selector);
        }
        *idx += 1;
    }
    None
}

const fn inbound_selector_at(atom_idx: usize) -> Option<EndpointSelector> {
    EndpointSelector::inbound_evidence(atom_idx)
}

const fn atom_matches_selector(
    atom_idx: usize,
    atom: eff::EffAtom,
    target: EndpointSelector,
) -> bool {
    if target.is_outbound() {
        return EndpointSelector::outbound(atom).same(target);
    }
    matches!(inbound_selector_at(atom_idx), Some(selector) if selector.same(target))
}

#[cfg(kani)]
mod kani;

#[cfg(test)]
mod pruning_tests {
    use super::*;

    #[test]
    fn cached_parallel_selectors_match_pairwise_reference() {
        let mut events = EffList::<16>::new_partitioned(8, 0, 0);
        let mut outbound = [0u64; 16];
        let mut destinations = [[0u8; 2]; 16];
        for (i, key) in outbound.iter_mut().enumerate().take(8) {
            let atom = eff::EffAtom {
                from: (i % 2) as u8,
                to: ((i + 1) % 2) as u8,
                label: (i % 3) as u8,
                payload: crate::eff::EventPayload::Wire(0),
                origin: eff::EventOrigin::User,
                lane: (i % 4) as u8,
            };
            events.push_event_mut(atom);
            *key = EndpointSelector::outbound(atom).0;
            destinations[i] = [atom.to, atom.lane];
        }
        for left_start in 0..10 {
            for left_end in 0..10 {
                for right_start in 0..10 {
                    for right_end in 0..10 {
                        let expected = (left_start..left_end.min(events.len())).any(|left| {
                            (right_start..right_end.min(events.len())).any(|right| {
                                let a = events.atom_at(left);
                                let b = events.atom_at(right);
                                (EndpointSelector::outbound(a).same(EndpointSelector::outbound(b))
                                    && (a.to != b.to || a.lane == b.lane))
                                    || inbound_selector_at(left)
                                        .unwrap()
                                        .same(inbound_selector_at(right).unwrap())
                            })
                        });
                        assert_eq!(
                            parallel_endpoint_selector_conflicts(
                                &outbound,
                                &destinations,
                                &sorted_selector_events(&outbound, events.len()),
                                events.len(),
                                (left_start, left_end, right_start, right_end)
                            ),
                            expected
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn inbound_range_membership_matches_event_scan() {
        let mut events = EffList::<16>::new_partitioned(8, 0, 0);
        for label in 0..8 {
            events.push_event_mut(eff::EffAtom {
                from: 0,
                to: 1,
                label,
                payload: crate::eff::EventPayload::Wire(0),
                origin: eff::EventOrigin::User,
                lane: 0,
            });
        }
        for index in 0..12 {
            let target = EndpointSelector::inbound_evidence(index).unwrap();
            for start in 0..12 {
                for end in 0..12 {
                    let expected = (start..end.min(events.len()))
                        .any(|i| atom_matches_selector(i, events.atom_at(i), target));
                    assert_eq!(
                        range_contains_endpoint_selector(&events, start, end, target),
                        expected
                    );
                    let first = start < end && start < events.len() && start == index;
                    assert_eq!(
                        first_visible_endpoint_matches(
                            events.scope_markers(),
                            &events,
                            start,
                            end,
                            target,
                            0
                        ),
                        first
                    );
                }
            }
        }
    }
}

#[cfg(all(test, hibana_repo_tests))]
mod roll_tests {
    use super::*;
    use crate::eff::EventOrigin;

    #[test]
    fn the_same_conditional_actor_reference_keeps_the_acquisition_before_use() {
        use crate::g::{SourceActorImage, SourceScope};
        let mut source = EffList::<2>::new_partitioned(2, 0, 0);
        for event in 0..2 {
            source.push_event_mut(eff::EffAtom {
                from: event * 2,
                to: event * 2 + 1,
                label: event,
                payload: crate::eff::EventPayload::Wire(0),
                origin: EventOrigin::User,
                lane: 0,
            });
        }
        let paths = BranchPaths::<2>::new(source.scope_markers());
        let choice = SourceScope {
            start: 0,
            split: 1,
            stop: 2,
        };
        let image =
            SourceActorImage::<2, 1>::causal_fixture(&[[4, 256], [256, 3]], &[(choice, [0, 1])]);
        assert!(!outbound_roll_head(
            &source,
            Some(image.event_actors()),
            &paths,
            0,
            1
        ));
        assert!(outbound_roll_head(&source, None, &paths, 0, 1));
    }

    #[test]
    fn projection_validation_rejects_only_the_competing_public_contract() {
        for first_label in [0, 3, 24, 255] {
            for next_label in [0, 3, 24, 255] {
                for first_schema in [0, 1, u32::MAX] {
                    for next_schema in [0, 1, u32::MAX] {
                        let mut source = EffList::<5>::new_partitioned(3, 2, 0);
                        source.push_event_mut(eff::EffAtom {
                            from: 0,
                            to: 1,
                            label: first_label,
                            payload: crate::eff::EventPayload::Wire(first_schema),
                            origin: EventOrigin::User,
                            lane: 0,
                        });
                        source.push_event_mut(eff::EffAtom {
                            from: 1,
                            to: 0,
                            label: 24,
                            payload: crate::eff::EventPayload::Wire(0),
                            origin: EventOrigin::User,
                            lane: 0,
                        });
                        source.push_event_mut(eff::EffAtom {
                            from: 0,
                            to: 1,
                            label: next_label,
                            payload: crate::eff::EventPayload::Wire(next_schema),
                            origin: EventOrigin::User,
                            lane: 0,
                        });
                        source.push_roll_scope_mut(
                            super::super::ScopeId::new(ScopeKind::Roll, 0),
                            0,
                            1,
                        );
                        assert_eq!(
                            roll_reentry_endpoint_conflict(&source, None).is_none(),
                            first_label != next_label || first_schema != next_schema
                        );
                    }
                }
            }
        }
    }
}
