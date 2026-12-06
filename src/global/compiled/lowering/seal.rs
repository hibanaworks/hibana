use crate::{
    g::ProgramSourceError,
    global::{
        compiled::lowering::CompiledProgramImage,
        const_dsl::{
            EffList, ScopeKind, first_visible_controller,
            first_visible_endpoint_selector_conflicts_from_markers,
            local_route_observer_paths_mergeable, route_arm_ranges_from_first_enter,
        },
        role_program::{
            LaneWord, compact_local_step_count, lane_word_count, logical_lane_count_for_role,
        },
    },
};

#[cfg(kani)]
mod kani;
mod passive_child;
pub(crate) use passive_child::validate_passive_child_projection_guarantees;
#[cfg(all(test, hibana_repo_tests))]
mod tests;

const PARTICIPATING_ROLE_BYTES: usize = (u8::MAX as usize + 1) / 8;

// First local selector facts for one complete source arm. A self-send is
// outbound, matching next_local_endpoint_selector's sender-first priority.
struct RouteObserverFacts {
    present: [u8; PARTICIPATING_ROLE_BYTES],
    outbound: [u8; PARTICIPATING_ROLE_BYTES],
    seen: usize,
}

impl RouteObserverFacts {
    const EMPTY: Self = Self {
        present: [0; PARTICIPATING_ROLE_BYTES],
        outbound: [0; PARTICIPATING_ROLE_BYTES],
        seen: 0,
    };

    // True means this event establishes a new outbound first selector.
    const fn record(&mut self, atom: crate::eff::EffAtom) -> bool {
        let sender = atom.from as usize;
        let receiver = atom.to as usize;
        let sender_bit = 1u8 << (sender % 8);
        let first_sender = self.present[sender / 8] & sender_bit == 0;
        if first_sender {
            self.outbound[sender / 8] |= sender_bit;
            self.present[sender / 8] |= sender_bit;
            self.seen += 1;
        }
        let receiver_bit = 1u8 << (receiver % 8);
        if self.present[receiver / 8] & receiver_bit == 0 {
            self.present[receiver / 8] |= receiver_bit;
            self.seen += 1;
        }
        first_sender
    }
}

#[cfg(all(test, hibana_repo_tests))]
#[derive(Default, Debug)]
struct RouteObserverWork {
    census_event_visits: usize,
    event_visits: usize,
    word_visits: usize,
}

const LANE_FACT_WORDS: usize = lane_word_count(u8::MAX as usize + 1);

#[derive(Clone, Copy)]
pub(super) struct ExactRoleFacts {
    pub(super) local_step_count: u16,
    pub(super) active_lane_count: u16,
    pub(super) endpoint_lane_slot_count: u16,
    pub(super) logical_lane_count: u16,
}

#[inline(always)]
const fn lane_word_parts(lane: usize) -> (usize, LaneWord) {
    let bits = LaneWord::BITS as usize;
    (lane / bits, 1u32 << (lane % bits))
}

#[inline(always)]
const fn encode_u16_count(value: usize) -> u16 {
    if value > u16::MAX as usize {
        panic!("compiled role count overflow");
    }
    value as u16
}

#[inline(always)]
const fn insert_lane(words: &mut [LaneWord; LANE_FACT_WORDS], lane: usize) -> bool {
    let (word_idx, bit) = lane_word_parts(lane);
    let seen = (words[word_idx] & bit) != 0;
    if !seen {
        words[word_idx] |= bit;
    }
    !seen
}

pub(super) const fn exact_role_facts<const E: usize>(
    eff_list: &EffList<E>,
    rows: crate::global::role_program::LocalRows<'_, E>,
) -> ExactRoleFacts {
    let mut active_lanes = [0u32; LANE_FACT_WORDS];
    let mut local_len = 0usize;
    let mut active_lane_count = 0usize;
    let mut endpoint_lane_slot_count = 0usize;
    let mut idx = 0usize;
    while idx < eff_list.len() {
        let atom = eff_list.atom_at(idx);
        let count = rows.count(eff_list, idx);
        if count != 0 {
            local_len += count;
            let lane = atom.lane as usize;
            let lane_slot_count = lane + 1;
            if lane_slot_count > endpoint_lane_slot_count {
                endpoint_lane_slot_count = lane_slot_count;
            }
            if insert_lane(&mut active_lanes, lane) {
                active_lane_count += 1;
            }
        }
        idx += 1;
    }

    if endpoint_lane_slot_count == 0 {
        endpoint_lane_slot_count = 1;
    }
    let logical_lane_count =
        logical_lane_count_for_role(active_lane_count, endpoint_lane_slot_count);

    ExactRoleFacts {
        local_step_count: compact_local_step_count(local_len),
        active_lane_count: encode_u16_count(active_lane_count),
        endpoint_lane_slot_count: encode_u16_count(endpoint_lane_slot_count),
        logical_lane_count: encode_u16_count(logical_lane_count),
    }
}

// Count the exact global participant set once, as in the previous mask pass.
const fn participating_role_count<const E: usize>(
    eff_list: &EffList<E>,
    #[cfg(all(test, hibana_repo_tests))] work: &mut RouteObserverWork,
) -> usize {
    let mut roles = [0u8; PARTICIPATING_ROLE_BYTES];
    let mut count = 0;
    let mut event = 0;
    while event < eff_list.len() {
        #[cfg(all(test, hibana_repo_tests))]
        {
            work.census_event_visits += 1;
        }
        let atom = eff_list.atom_at(event);
        let mut side = 0;
        while side < 2 {
            let role = if side == 0 { atom.from } else { atom.to };
            let word = role as usize / 8;
            let bit = 1u8 << (role % 8);
            if roles[word] & bit == 0 {
                roles[word] |= bit;
                count += 1;
            }
            side += 1;
        }
        event += 1;
    }
    count
}

// Compute every role's first selector together. Later occurrences cannot
// replace a role's first selector; both endpoints still establish presence.
#[cfg(all(test, hibana_repo_tests))]
const fn route_observer_facts<const E: usize>(
    eff_list: &EffList<E>,
    start: usize,
    end: usize,
    participant_count: usize,
    work: &mut RouteObserverWork,
) -> RouteObserverFacts {
    let mut facts = RouteObserverFacts::EMPTY;
    let mut event_idx = start;
    // All first heads are fixed once every global participant has appeared.
    while event_idx < end && facts.seen < participant_count {
        work.event_visits += 1;
        facts.record(eff_list.atom_at(event_idx));
        event_idx += 1;
    }
    facts
}

// Global route authority and selector facts do not depend on a projected role.
// Validate them once per scope, then check every role's observer obligation.
pub(crate) const fn validate_route_projection_guarantees<const E: usize>(
    summary: &CompiledProgramImage,
    eff_list: &EffList<E>,
) -> Option<ProgramSourceError> {
    #[cfg(all(test, hibana_repo_tests))]
    let mut work = RouteObserverWork {
        census_event_visits: 0,
        event_visits: 0,
        word_visits: 0,
    };
    route_projection_error(
        summary,
        eff_list,
        #[cfg(all(test, hibana_repo_tests))]
        &mut work,
    )
}

const fn route_projection_error<const E: usize>(
    summary: &CompiledProgramImage,
    eff_list: &EffList<E>,
    #[cfg(all(test, hibana_repo_tests))] work: &mut RouteObserverWork,
) -> Option<ProgramSourceError> {
    let scope_markers = eff_list.scope_markers();
    // A valid source is nonempty, so zero also denotes an unused census.
    // Sources with no route need no observer facts at all.
    let mut participant_count = 0;
    let mut marker_idx = 0usize;
    while marker_idx < scope_markers.len() {
        let marker = scope_markers.at(marker_idx);
        if matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
            && marker.event.is_primary_enter()
        {
            if participant_count == 0 {
                participant_count = participating_role_count(
                    eff_list,
                    #[cfg(all(test, hibana_repo_tests))]
                    work,
                );
            }
            if let Some(error) = validate_route_scope(
                summary.compiled_program_role_count(),
                eff_list,
                scope_markers,
                marker_idx,
                participant_count,
                #[cfg(all(test, hibana_repo_tests))]
                work,
            ) {
                return Some(error);
            }
        }
        marker_idx += 1;
    }
    None
}

const fn validate_route_scope<const E: usize>(
    role_count: usize,
    eff_list: &EffList<E>,
    scope_markers: crate::global::const_dsl::ScopeMarkerView<'_>,
    route_enter_marker_idx: usize,
    participant_count: usize,
    #[cfg(all(test, hibana_repo_tests))] work: &mut RouteObserverWork,
) -> Option<ProgramSourceError> {
    let controller = match route_controller_and_selectors(eff_list, route_enter_marker_idx, None) {
        Ok(controller) => controller,
        Err(error) => return Some(error),
    };
    let [(arm0_start, arm0_end), (arm1_start, arm1_end)] =
        route_arm_ranges_from_first_enter(scope_markers, route_enter_marker_idx);
    let mut left = RouteObserverFacts::EMPTY;
    let mut right = RouteObserverFacts::EMPTY;
    let mut left_index = arm0_start;
    let mut right_index = arm1_start;
    // Alternate the independent arm scans so an early rejecting head in
    // either arm does not wait for the other arm's unrelated tail. A first
    // outbound operation cannot become inbound later in the same source arm.
    loop {
        let mut advanced = false;
        if left_index < arm0_end && left.seen < participant_count {
            #[cfg(all(test, hibana_repo_tests))]
            {
                work.event_visits += 1;
            }
            let atom = eff_list.atom_at(left_index);
            if left.record(atom) && atom.from != controller && (atom.from as usize) < role_count {
                return Some(ProgramSourceError::ProjectionRouteUnprojectable);
            }
            left_index += 1;
            advanced = true;
        }
        if right_index < arm1_end && right.seen < participant_count {
            #[cfg(all(test, hibana_repo_tests))]
            {
                work.event_visits += 1;
            }
            let atom = eff_list.atom_at(right_index);
            if right.record(atom) && atom.from != controller && (atom.from as usize) < role_count {
                return Some(ProgramSourceError::ProjectionRouteUnprojectable);
            }
            right_index += 1;
            advanced = true;
        }
        if !advanced {
            break;
        }
    }
    // The source constructor guarantees disjoint, contiguous arms. Therefore
    // inbound selectors in opposite arms have different source identities:
    // the old observer walk cannot continue past its first pair. Apart from
    // the already-checked controller, both first selectors must be inbound or
    // both must be absent. Check those facts for eight roles at a time.
    let mut word = 0;
    while word * 8 < role_count {
        #[cfg(all(test, hibana_repo_tests))]
        {
            work.word_visits += 1;
        }
        let mut invalid =
            (left.present[word] ^ right.present[word]) | left.outbound[word] | right.outbound[word];
        if word == controller as usize / 8 {
            invalid &= !(1u8 << (controller % 8));
        }
        let remaining = role_count - word * 8;
        if remaining < 8 {
            invalid &= (1u8 << remaining) - 1;
        }
        if invalid != 0 {
            return Some(ProgramSourceError::ProjectionRouteUnprojectable);
        }
        word += 1;
    }
    None
}

/// Route shape and wire selectors are the same obligations for logical-role
/// and ownership-aware projection. Knowledge is checked over the corresponding
/// local operations separately.
pub(crate) const fn validate_route_control_shapes<const E: usize>(
    eff_list: &EffList<E>,
    actors: Option<&[crate::g::ActorPair]>,
) -> Option<ProgramSourceError> {
    let markers = eff_list.scope_markers();
    let mut index = 0;
    while index < markers.len() {
        let marker = markers.at(index);
        if matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
            && marker.event.is_primary_enter()
            && let Err(error) = route_controller_and_selectors(eff_list, index, actors)
        {
            return Some(error);
        }
        index += 1;
    }
    None
}

const fn route_controller_and_selectors<const E: usize>(
    eff_list: &EffList<E>,
    route_enter_marker_idx: usize,
    actors: Option<&[crate::g::ActorPair]>,
) -> Result<u8, ProgramSourceError> {
    let scope_markers = eff_list.scope_markers();
    let [(arm0_start, arm0_end), (arm1_start, arm1_end)] =
        route_arm_ranges_from_first_enter(scope_markers, route_enter_marker_idx);
    let route_scope = scope_markers.at(route_enter_marker_idx).scope_id;
    let has_dynamic_resolver = scope_has_dynamic_resolver(eff_list, route_scope);
    // A resolver is issued to one logical view. An implicit choice can instead
    // originate in distinct views owned by the same source-derived actor.
    let owners = if has_dynamic_resolver { None } else { actors };
    if first_visible_controller(eff_list, (arm0_start, arm0_end), owners)
        .merge(first_visible_controller(
            eff_list,
            (arm1_start, arm1_end),
            owners,
        ))
        .unique()
        .is_none()
    {
        return Err(ProgramSourceError::RouteControllerMismatch);
    }
    if !has_dynamic_resolver
        && first_visible_endpoint_selector_conflicts_from_markers(
            eff_list,
            arm0_start,
            arm0_end,
            arm1_start,
            arm1_end,
            route_enter_marker_idx + 1,
            route_enter_marker_idx + 1,
        )
    {
        return Err(ProgramSourceError::ProjectionRouteUnprojectable);
    }
    Ok(eff_list.atom_at(arm0_start).from)
}

#[inline(always)]
#[cfg(any(kani, all(test, hibana_repo_tests)))]
const fn route_role_has_branch_knowledge(
    role: u8,
    controller: u8,
    observer_paths_mergeable: bool,
) -> bool {
    role == controller || observer_paths_mergeable
}

#[inline(always)]
const fn scope_has_dynamic_resolver<const E: usize>(
    eff_list: &EffList<E>,
    route_scope: crate::global::const_dsl::ScopeId,
) -> bool {
    eff_list.resolver_for_scope(route_scope).is_some()
}

mod diagnostic;
pub(crate) use diagnostic::projection_diagnostic;
