use super::{RoleImageRef, invalid_resident_descriptor, validation::ValidationRows};
use crate::global::const_dsl::ScopeId;
use crate::global::role_program::RoleLocalDirection;

const fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    bytes[offset] as u16 | (bytes[offset + 1] as u16) << 8
}

struct OfferAlternativeReader<'a> {
    effects: &'a [u16],
    keys: &'a [u16],
    image: &'a RoleImageRef,
    bytes: &'a [u8],
    count: usize,
    route_scopes: usize,
    route_index: usize,
    permutation: usize,
    heads: usize,
    forks: usize,
    outer: usize,
}

impl<'a> OfferAlternativeReader<'a> {
    const fn new<const E: usize>(image: &'a RoleImageRef, rows: &'a ValidationRows<E>) -> Self {
        let count = image.columns.events.len as usize;
        let predecessors = image.topology_start() + image.columns.route_scopes.len as usize * 8;
        let permutation = predecessors + count * 2;
        let heads = permutation + count * 4;
        Self {
            effects: rows.effects.split_at(rows.len).0,
            keys: rows.keys.split_at(rows.len).0,
            image,
            bytes: image.blob.as_slice(),
            count,
            route_scopes: image.columns.route_scopes.offset as usize,
            route_index: image.route_index_start as usize,
            permutation,
            heads,
            forks: heads + count * 2,
            outer: heads + count * 4,
        }
    }

    const fn effect(&self, step: usize) -> usize {
        self.effects[step] as usize
    }

    const fn key(&self, step: usize) -> u16 {
        self.keys[step]
    }

    const fn left_contains(&self, target: u16, step: usize) -> bool {
        let slot = read_u16(self.bytes, self.forks + target as usize * 2);
        let scope = match ScopeId::decode_raw(read_u16(
            self.bytes,
            self.route_scopes + slot as usize * 2,
        )) {
            Some(scope) => scope,
            None => invalid_resident_descriptor(),
        };
        self.image.program().source_route_separates(
            scope,
            self.effect(step),
            self.effect(target as usize),
        )
    }

    const fn expected_fork(&self, before: usize, after: usize) -> Option<usize> {
        let Some((scope, _)) = self
            .image
            .program()
            .source_separating_route(self.effect(before), self.effect(after))
        else {
            return None;
        };
        if scope.raw() >= self.image.columns.route_index_len {
            invalid_resident_descriptor();
        }
        let slot = read_u16(self.bytes, self.route_index + scope.raw() as usize * 2);
        if slot == u16::MAX {
            invalid_resident_descriptor();
        }
        Some(slot as usize)
    }
}

impl RoleImageRef {
    /// The compact index starts at a constructor-checked offset. Auxiliary
    /// addresses use that base, without rebuilding the packed column layout.
    const fn topology_start(&self) -> usize {
        self.route_index_start as usize + self.columns.route_index_len as usize * 2
    }

    const fn predecessor_start(&self) -> usize {
        self.topology_start() + self.columns.route_scopes.len as usize * 8
    }

    const fn view_lane_index_start(&self) -> usize {
        self.predecessor_start()
            + if self.columns.route_scopes.len == 0 {
                0
            } else {
                self.local_step_count() * 2
            }
    }

    const fn lane_successor_start(&self) -> usize {
        self.view_lane_index_start() + self.local_step_count() * 2
    }

    const fn alternative_head_start(&self) -> usize {
        self.lane_successor_start() + self.local_step_count() * 2
    }

    /// Next alternative for the exact logical view and lane of this row.
    /// Known forks are skipped through their sealed enclosing links.
    pub(crate) fn next_offer_lane_alternative(
        &self,
        step: usize,
        preview: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Option<usize> {
        if step >= self.local_step_count() {
            invalid_resident_descriptor();
        }
        if self.columns.route_scopes.len == 0 {
            return None;
        }
        let heads = self.alternative_head_start();
        let forks = heads + self.columns.events.len as usize * 2;
        let outer = forks + self.columns.events.len as usize * 2;
        let scopes = self.columns.route_scopes.offset as usize;
        let bytes = self.blob.as_slice();
        let mut target = read_u16(bytes, heads + step * 2);
        while target != u16::MAX {
            let slot = read_u16(bytes, forks + target as usize * 2);
            let scope = match ScopeId::decode_raw(read_u16(bytes, scopes + slot as usize * 2)) {
                Some(scope) => scope,
                None => invalid_resident_descriptor(),
            };
            if preview(scope).is_none() {
                return Some(target as usize);
            }
            target = read_u16(bytes, outer + target as usize * 2);
        }
        None
    }

    /// Reconstruct every record and chain from source separation and the
    /// independently sealed view/lane permutation. Future
    /// targets are checked before their outer links are used by this sweep.
    const fn validate_offer_alternatives<const E: usize>(&self, rows: &ValidationRows<E>) {
        let plan = OfferAlternativeReader::new(self, rows);
        if plan.count == 0 {
            return;
        }
        let mut active = u16::MAX;
        let mut slot = plan.count;
        let mut current = read_u16(plan.bytes, plan.permutation + (slot - 1) * 2) as usize;
        let mut current_key = plan.key(current);
        while slot != 0 {
            slot -= 1;
            while active != u16::MAX && !plan.left_contains(active, current) {
                active = read_u16(plan.bytes, plan.outer + active as usize * 2);
            }
            if read_u16(plan.bytes, plan.heads + current * 2) != active {
                invalid_resident_descriptor();
            }
            let mut expected_fork = None;
            let previous = if slot == 0 {
                current
            } else {
                read_u16(plan.bytes, plan.permutation + (slot - 1) * 2) as usize
            };
            let previous_key = if slot == 0 {
                current_key
            } else {
                plan.key(previous)
            };
            if slot != 0 {
                if previous_key == current_key {
                    while active != u16::MAX && !plan.left_contains(active, previous) {
                        active = read_u16(plan.bytes, plan.outer + active as usize * 2);
                    }
                    expected_fork = plan.expected_fork(previous, current);
                } else {
                    active = u16::MAX;
                }
            }
            let fork = read_u16(plan.bytes, plan.forks + current * 2);
            let outer = read_u16(plan.bytes, plan.outer + current * 2);
            match expected_fork {
                Some(expected) => {
                    if fork as usize != expected
                        || outer != active
                        || (outer != u16::MAX && outer as usize <= current)
                    {
                        invalid_resident_descriptor();
                    }
                    active = current as u16;
                }
                None => {
                    if fork != u16::MAX || outer != u16::MAX {
                        invalid_resident_descriptor();
                    }
                }
            }
            current = previous;
            current_key = previous_key;
        }
    }

    #[inline(always)]
    pub(crate) const fn next_lane_step(&self, step: usize) -> usize {
        if step >= self.local_step_count() {
            invalid_resident_descriptor();
        }
        self.topology_u16(self.lane_successor_start() + step * 2) as usize
    }

    const fn topology_u16(&self, offset: usize) -> u16 {
        let bytes = self.blob.as_slice();
        bytes[offset] as u16 | (bytes[offset + 1] as u16) << 8
    }

    const fn view_lane_step_key(&self, step: usize) -> u32 {
        ((self.local_step_logical_role(step) as u32) << 24)
            | ((self.blob.byte_at(self.columns.lanes.offset as usize + step) as u32) << 16)
            | step as u32
    }

    const fn view_lane_step_at(&self, slot: usize) -> usize {
        let step = self.topology_u16(self.view_lane_index_start() + slot * 2) as usize;
        if step >= self.local_step_count() {
            invalid_resident_descriptor();
        }
        step
    }

    /// The latest causally preceding action of the same logical view. The
    /// compiler omits independent and alternative siblings from this link.
    const fn view_predecessor(&self, step: usize) -> Option<usize> {
        let prior = self.topology_u16(self.predecessor_start() + step * 2);
        if prior == u16::MAX {
            None
        } else {
            Some(prior as usize)
        }
    }

    pub(crate) const fn route_arm_first_operation(
        &self,
        slot: usize,
        arm: u8,
        receive: bool,
    ) -> Option<usize> {
        if slot >= self.columns.route_scopes.len as usize || arm > 1 {
            return None;
        }
        let at =
            self.topology_start() + (slot * 2 + arm as usize) * 4 + if receive { 0 } else { 2 };
        let step = self.topology_u16(at);
        if step == u16::MAX {
            None
        } else {
            Some(step as usize)
        }
    }

    pub(crate) fn route_arm_view_lane_entry(
        &self,
        slot: usize,
        arm: u8,
        view: u8,
        lane: u8,
    ) -> Option<usize> {
        let range = self.route_arm_event_row_by_slot(slot, arm);
        if range.is_absent_or_zero_len() {
            return None;
        }
        let step = self.view_lane_step_at_or_after(view, lane, range.start())?;
        if step >= range.end() {
            return None;
        }
        if self
            .view_predecessor(step)
            .is_some_and(|prior| prior >= range.start())
        {
            None
        } else {
            Some(step)
        }
    }

    /// Lower bound in the sealed `(logical view, lane, local row)` index.
    /// Ordinary receives use the same index without inventing a route.
    pub(crate) fn view_lane_step_at_or_after(
        &self,
        view: u8,
        lane: u8,
        start: usize,
    ) -> Option<usize> {
        self.find_view_lane_step(view, lane, start, |_| core::ops::ControlFlow::Break(()))
    }

    /// Continue at the next index slot for completed or nonlocal rows.
    /// The inspector may continue at a strictly later local row. An excluded
    /// arm can skip its entire source interval with one new bound.
    pub(crate) fn find_view_lane_step(
        &self,
        view: u8,
        lane: u8,
        start: usize,
        mut inspect: impl FnMut(usize) -> core::ops::ControlFlow<(), usize>,
    ) -> Option<usize> {
        let count = self.local_step_count();
        if start >= count {
            return None;
        }
        let prefix = (u32::from(view) << 8) | u32::from(lane);
        let mut slot = self.view_lane_slot_at_or_after(prefix, start, 0);
        while slot < count {
            let step = self.view_lane_step_at(slot);
            if self.view_lane_step_key(step) >> 16 != prefix {
                break;
            }
            match inspect(step) {
                core::ops::ControlFlow::Break(()) => return Some(step),
                core::ops::ControlFlow::Continue(start) => {
                    slot += 1;
                    if start != step + 1 {
                        if start <= step {
                            crate::invariant();
                        }
                        if start >= count {
                            break;
                        }
                        slot = self.view_lane_slot_at_or_after(prefix, start, slot);
                    }
                }
            }
        }
        None
    }

    fn view_lane_slot_at_or_after(&self, prefix: u32, start: usize, mut low: usize) -> usize {
        let key = (prefix << 16) | start as u32;
        let mut high = self.local_step_count();
        while low < high {
            let mid = low + (high - low) / 2;
            if self.view_lane_step_key(self.view_lane_step_at(mid)) < key {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        low
    }

    /// Static repetition entries for this exact view/lane. The constructor
    /// checks the forward links against source scopes; no progress is stored.
    pub(crate) fn roll_offer_heads(&self, view: u8, lane: u8) -> impl Iterator<Item = usize> + '_ {
        let count = self.local_step_count();
        let prefix = (u32::from(view) << 8) | u32::from(lane);
        let mut position = if self.columns.roll_scopes.len == 0 {
            count
        } else {
            self.view_lane_slot_at_or_after(prefix, 0, 0)
        };
        let heads = self.columns.roll_offer_heads().start;
        core::iter::from_fn(move || {
            if position == count
                || self.view_lane_step_key(self.view_lane_step_at(position)) >> 16 != prefix
            {
                return None;
            }
            let next = read_u16(self.blob.as_slice(), heads + position * 2);
            if next == u16::MAX {
                position = count;
                None
            } else {
                position = next as usize + 1;
                Some(self.view_lane_step_at(next as usize))
            }
        })
    }

    pub(super) const fn validate_route_topology<const E: usize>(&self, rows: &ValidationRows<E>) {
        let count = self.local_step_count();
        let bytes = self.blob.as_slice();
        let successors = self.lane_successor_start();
        let mut next = [count; 256];
        let mut step = count;
        while step != 0 {
            step -= 1;
            let lane = self.blob.byte_at(self.columns.lanes.offset as usize + step) as usize;
            if read_u16(bytes, successors + step * 2) as usize != next[lane] {
                invalid_resident_descriptor();
            }
            next[lane] = step;
        }
        let mut last_view = [None; 256];
        let permutation = self.view_lane_index_start();
        let predecessors = self.predecessor_start();
        let mut step = 0;
        let mut previous_key = None;
        while step < count {
            let indexed = read_u16(bytes, permutation + step * 2) as usize;
            if indexed >= count {
                invalid_resident_descriptor();
            }
            let key = (rows.keys[indexed] as u32) << 16 | indexed as u32;
            if let Some(previous) = previous_key
                && key <= previous
            {
                invalid_resident_descriptor();
            }
            previous_key = Some(key);
            if self.columns.route_scopes.len == 0 {
                step += 1;
                continue;
            }
            let view = (rows.keys[step] >> 8) as usize;
            let effect = rows.effects[step] as usize;
            let mut expected = last_view[view];
            while let Some(prior) = expected {
                let Some(cut) = self
                    .program()
                    .source_predecessor_cut(rows.effects[prior] as usize, effect)
                else {
                    break;
                };
                let mut candidate = rows.bound(cut);
                expected = None;
                while candidate != 0 {
                    candidate -= 1;
                    if (rows.keys[candidate] >> 8) as usize == view {
                        expected = Some(candidate);
                        break;
                    }
                }
            }
            let raw = read_u16(bytes, predecessors + step * 2);
            let actual = if raw == u16::MAX {
                None
            } else {
                Some(raw as usize)
            };
            if !matches!((actual, expected), (None, None))
                && !matches!((actual, expected), (Some(a), Some(b)) if a == b)
            {
                invalid_resident_descriptor();
            }
            last_view[view] = Some(step);
            step += 1;
        }
        if self.columns.route_scopes.len != 0 {
            self.validate_offer_alternatives(rows);
        }
        if self.columns.roll_scopes.len != 0 {
            let heads = self.columns.roll_offer_heads().start;
            let mut next = u16::MAX;
            let mut key = u16::MAX;
            let mut slot = count;
            while slot != 0 {
                slot -= 1;
                let step = read_u16(bytes, permutation + slot * 2) as usize;
                if rows.keys[step] != key {
                    key = rows.keys[step];
                    next = u16::MAX;
                }
                let effect = rows.effects[step] as usize;
                if let Some(roll) = self.program().source_roll_containing(effect, effect + 1) {
                    let previous = if slot == 0 {
                        None
                    } else {
                        let step = read_u16(bytes, permutation + (slot - 1) * 2) as usize;
                        if rows.keys[step] == key {
                            Some(rows.effects[step] as usize)
                        } else {
                            None
                        }
                    };
                    let inside = match previous {
                        None => false,
                        Some(before) => {
                            match self.program().source_roll_containing(before, effect + 1) {
                                Some(parent) => parent.same(roll),
                                None => false,
                            }
                        }
                    };
                    if !inside {
                        next = slot as u16;
                    }
                }
                if read_u16(bytes, heads + slot * 2) != next {
                    invalid_resident_descriptor();
                }
            }
        }
        if self.columns.route_scopes.len != 0 {
            self.validate_route_arm_entries(rows);
        }
    }

    const fn validate_route_arm_entries<const E: usize>(&self, rows: &ValidationRows<E>) {
        // Cache the first row of either direction in the suffix. An arm needs
        // only its first row and that row's first opposite direction.
        let mut opposite = [u16::MAX; E];
        let mut first = [u16::MAX; 2];
        let mut step = rows.len;
        while step != 0 {
            step -= 1;
            let receive = matches!(rows.directions[step], RoleLocalDirection::Recv) as usize;
            opposite[step] = first[1 - receive];
            first[receive] = step as u16;
        }
        let entries = self.columns.route_entry_steps().start;
        let bytes = self.blob.as_slice();
        let mut slot = 0;
        while slot < self.columns.route_scopes.len as usize {
            let mut arm = 0;
            while arm < 2 {
                let row = self.route_arm_event_row_by_slot(slot, arm);
                let mut expected = [u16::MAX; 2];
                if !row.is_absent_or_zero_len() {
                    let start = row.start();
                    let receive =
                        matches!(rows.directions[start], RoleLocalDirection::Recv) as usize;
                    expected[receive] = start as u16;
                    let other = opposite[start];
                    if (other as usize) < row.end() {
                        expected[1 - receive] = other;
                    }
                }
                let at = entries + (slot * 2 + arm as usize) * 4;
                if read_u16(bytes, at) != expected[1] || read_u16(bytes, at + 2) != expected[0] {
                    invalid_resident_descriptor();
                }
                arm += 1;
            }
            slot += 1;
        }
    }
}
