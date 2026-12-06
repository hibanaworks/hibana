use super::super::super::{EventArmView, EventCursor, ScopeId};

#[cfg(kani)]
mod kani;

#[cfg(all(test, hibana_repo_tests))]
mod credit_ancestor_tests;
#[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
mod credit_observation;
#[cfg(all(test, hibana_repo_tests))]
mod tests;

#[inline]
fn read_word_pair(words: &[u32; 2]) -> u64 {
    u64::from(words[0]) | (u64::from(words[1]) << 32)
}

#[inline]
fn write_word_pair(words: &mut [u32; 2], value: u64) {
    words[0] = value as u32;
    words[1] = (value >> 32) as u32;
}

impl EventCursor {
    fn roll_credit_word_start(&self) -> usize {
        self.roll_epoch_word_start()
            + 2 * self
                .machine()
                .event_program()
                .footprint()
                .borrow_epoch_count
    }

    fn roll_credit_words(&self, scope: ScopeId) -> usize {
        let slot = crate::invariant_some(self.machine().event_program().roll_scope_slot(scope));
        self.roll_credit_word_start() + 2 * slot
    }

    pub(super) fn completed_roll_credits(&self, scope: ScopeId) -> u64 {
        let index = self.roll_credit_words(scope);
        let words = self.completed_event_words();
        read_word_pair(crate::invariant_some(words[index..].first_chunk()))
    }

    fn set_completed_roll_credits(&mut self, scope: ScopeId, value: u64) {
        let index = self.roll_credit_words(scope);
        #[cfg(any(kani, all(test, any(hibana_repo_tests, hibana_generated_protocols))))]
        self.record_completion_mutation();
        let words =
            crate::invariant_some(self.completed_event_words_mut()[index..].first_chunk_mut());
        write_word_pair(words, value);
    }

    /// The outermost repeated child with an unconsumed completed visit can
    /// contribute to this parent while its current visit keeps progressing.
    pub(crate) fn credited_roll_child(&self, parent: ScopeId, index: usize) -> Option<ScopeId> {
        if !matches!(
            parent.kind(),
            Some(crate::global::const_dsl::ScopeKind::Roll)
        ) || self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            == 0
        {
            return None;
        }
        let parent_row = crate::invariant_some(self.machine().roll_scope_row(parent));
        if index < parent_row.start() || parent_row.end() <= index {
            return None;
        }
        let credit_start = self.roll_credit_word_start();
        let credits = self.completed_event_words();
        let mut found = None;
        for scope in self.machine().event_program().roll_ancestors(index) {
            if scope.same(parent) {
                break;
            }
            let slot = crate::invariant_some(self.machine().event_program().roll_scope_slot(scope));
            if read_word_pair(crate::invariant_some(
                credits[credit_start + 2 * slot..].first_chunk(),
            )) != 0
            {
                found = Some(scope);
            }
        }
        found
    }

    pub(crate) fn roll_reentry_preserved_child(
        &self,
        parent: ScopeId,
        index: usize,
        entry: Option<usize>,
    ) -> Option<ScopeId> {
        let entry = entry?;
        let child = self.credited_roll_child(parent, index)?;
        if self.roll_scope_contains_index(child, entry) {
            return None;
        }
        self.roll_has_parallel_entry(child, entry).then_some(child)
    }

    fn roll_has_parallel_entry(&self, child: ScopeId, entry: usize) -> bool {
        let program = self.program_ref();
        let source = crate::invariant_some(self.machine().event_program().operation_at(entry))
            .0
            .dense_ordinal();
        program.source_roll_has_parallel_entry(child, source)
    }

    /// A child restart retains a completed parent visit, including completion
    /// supplied by a parallel sibling that has already entered its next visit.
    /// The entering child's own current visit must still be complete.
    pub(super) fn roll_reset_retains_credit(
        &self,
        child: ScopeId,
        entry: Option<usize>,
        selected: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        if self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            == 0
        {
            return false;
        }
        let Some(child_row) = self.machine().roll_scope_row(child) else {
            return false;
        };
        if self.completed_roll_credits(child) != 0 {
            return true;
        }
        // Every retained roll row is a nonempty, exact projection of its
        // source interval. A containing local parent is therefore on this
        // child's checked source ancestry, including equal projected spans.
        // The kernel supplies its immutable committed-choice snapshot here:
        // the existential query may inspect parents from inner to outer.
        // Proper source ancestry already establishes distinctness and local
        // nesting, including the equal-span ordinal tie; those old filters
        // are discharged by RollCreditAncestors' source-derived coverage proof.
        #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
        self.record_roll_credit_work(true);
        for parent in self.program_ref().source_roll_parents(child) {
            #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
            self.record_roll_credit_work(false);
            let row = crate::invariant_some(self.machine().roll_scope_row(parent));
            if self.roll_scope_events_complete_at(parent, entry, selected)
                && (row.start()..row.end()).any(|index| {
                    !(child_row.start() <= index && index < child_row.end())
                        && self.event_lane_at(index).is_some()
                        && self.event_actor_is_local(index, selected) != Some(false)
                        && self.event_conflict_row_allows(
                            self.machine().event_conflict_for_index(index),
                            ScopeId::none(),
                            None,
                            selected,
                        )
                        && self.roll_has_parallel_entry(child, index)
                })
            {
                return true;
            }
        }
        false
    }

    pub(crate) fn roll_reentry_preserves_route(
        &self,
        parent: ScopeId,
        route: ScopeId,
        entry: usize,
    ) -> bool {
        let Some(row) = self.route_scope_rows(route) else {
            return false;
        };
        self.roll_reentry_preserved_child(parent, row.start(), Some(entry))
            .is_some_and(|child| self.route_scope_contained_in_roll_scope(route, child))
    }

    pub(crate) fn roll_reentry_clears_route(
        &self,
        restarting: ScopeId,
        route: ScopeId,
        entry: usize,
    ) -> bool {
        self.route_scope_contained_in_roll_scope(route, restarting)
            && !self.roll_reentry_preserves_route(restarting, route, entry)
    }

    pub(crate) fn roll_reentry_preserves_view(
        &self,
        parent: ScopeId,
        role: u8,
        entry: usize,
    ) -> bool {
        if self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            == 0
        {
            // No child can retain an independent visit, so no role can be
            // preserved. Its row identities cannot change this answer.
            return false;
        }
        let Some(row) = self.machine().roll_scope_row(parent) else {
            return false;
        };
        let mut used = false;
        for index in row.start()..row.end() {
            let (event, _) =
                crate::invariant_some(self.machine().event_program().operation_at(index));
            let atom = self.program_ref().event_atom_at(event.dense_ordinal());
            if atom.from == role
                || atom.to == role
                || atom.payload == crate::eff::EventPayload::Endpoint(role)
            {
                if self
                    .roll_reentry_preserved_child(parent, index, Some(entry))
                    .is_none()
                {
                    return false;
                }
                used = true;
            }
        }
        used
    }

    fn roll_epoch_word_start(&self) -> usize {
        (self.local_steps_len() + self.machine().event_program().footprint().roll_scope_count)
            .div_ceil(32)
    }

    pub(crate) fn roll_reentry_epoch(&self, scope: ScopeId) -> u64 {
        let slot = crate::invariant_some(self.machine().event_program().roll_scope_slot(scope));
        let index = self.roll_epoch_word_start() + 2 * slot;
        let words = self.completed_event_words();
        read_word_pair(crate::invariant_some(words[index..].first_chunk()))
    }

    pub(crate) fn completed_parallel_reentry(
        &self,
        start: usize,
        end: usize,
        selected: &mut dyn FnMut(ScopeId, EventArmView) -> Option<u8>,
    ) -> Option<(ScopeId, u64)> {
        if start >= end
            || self
                .machine()
                .event_program()
                .footprint()
                .borrow_epoch_count
                == 0
        {
            return None;
        }
        let program = self.program_ref();
        let mut selected_scope = None;
        for marker in 0..program.source_scope_marker_count() {
            let Some((scope, body_start, body_end)) = program.source_roll_at(marker) else {
                continue;
            };
            if body_start > start || end > body_end {
                continue;
            }
            let Some(row) = self.machine().roll_scope_row(scope) else {
                continue;
            };
            let mut committed = |scope| selected(scope, EventArmView::Committed);
            if !(row.start()..row.end())
                .any(|index| self.roll_scope_complete_for_entry(scope, index, &mut committed))
            {
                continue;
            }
            // A group in another arm would start a new visit too. Classify
            // coverage under the arm containing that whole proposed group,
            // rather than treating the preceding visit's arm as its input.
            // This reads source bounds only; borrowing still admits the live
            // frontier and does not select an arm or advance a roll epoch.
            let mut entry = |route| match (
                program.source_route_arm_for_event(route, start),
                program.source_route_arm_for_event(route, end - 1),
            ) {
                (Some(first), Some(last))
                    if first == last
                        && program.source_scope_bounds(route).is_some_and(
                            |(route_start, _, route_end)| {
                                body_start <= route_start && route_end <= body_end
                            },
                        ) =>
                {
                    Some(first)
                }
                _ => selected(route, EventArmView::Preview),
            };
            let covered = (row.start()..row.end()).all(|index| {
                if self.event_actor_is_local(index, &mut entry) == Some(false)
                    || !self.event_conflict_row_allows(
                        self.machine().event_conflict_for_index(index),
                        ScopeId::none(),
                        None,
                        &mut entry,
                    )
                {
                    return true;
                }
                let (event, _) =
                    crate::invariant_some(self.machine().event_program().operation_at(index));
                let source = event.dense_ordinal();
                // The borrow starts the new visit. Its causal continuation
                // remains outside the borrow and runs after the parallel join.
                (start <= source && source < end) || program.source_precedes(end - 1, source)
            });
            if covered {
                selected_scope = Some(
                    selected_scope.map_or(scope, |prior| self.deeper_roll_scope(prior, scope)),
                );
            }
        }
        selected_scope.map(|scope| (scope, self.roll_reentry_epoch(scope)))
    }

    pub(crate) fn borrowed_roll_reentry_is_current(
        &self,
        scope: ScopeId,
        epoch: u64,
        selected: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        self.roll_reentry_epoch(scope) == epoch
            && self.machine().roll_scope_row(scope).is_some_and(|row| {
                (row.start()..row.end())
                    .any(|index| self.roll_scope_complete_for_entry(scope, index, selected))
            })
    }

    /// A preserved child and its descendants retain their epochs. Check the same
    /// scope classification here and in the reverse-order completion update.
    fn preserved_roll_epoch(
        &self,
        restarting: ScopeId,
        candidate: ScopeId,
        start: usize,
        entry: Option<usize>,
    ) -> Option<ScopeId> {
        if candidate.same(restarting) {
            return None;
        }
        self.roll_reentry_preserved_child(restarting, start, entry)
            .filter(|ancestor| self.roll_scope_nested_within(candidate, *ancestor))
    }

    /// The body clears its live entry before route publication. A route reset
    /// can clear more events, but the entry is marked done only after every row.
    /// A committed guard that agrees with this event may be cleared or change
    /// to the same proposed arm, since its sealed path is the event's exact path.
    pub(crate) fn reset_entry_blocks_route(
        &self,
        body: ScopeId,
        entry: usize,
        route: ScopeId,
        old_arm: u8,
        selected: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        self.roll_scope_contains_index(body, entry)
            && self.event_lane_at(entry).is_some()
            && self.roll_reentry_preserved_child(body, entry, Some(entry)).is_none()
            && self.route_arm_for_index(route, entry) == Some(old_arm)
            // With no arm supplied this succeeds only for a static local actor.
            && self.event_actor_is_local(entry, &mut |_| None) == Some(true)
            && self.event_conflict_row_allows(
                self.event_conflict_for_index(entry), ScopeId::none(), None, selected,
            )
    }

    fn epoch_contained(
        restarting: ScopeId,
        (start, end): (usize, usize),
        candidate: ScopeId,
        row: crate::global::event_program::LocalEventRowSet,
    ) -> bool {
        start <= row.start()
            && row.end() <= end
            && (candidate.same(restarting)
                || row.start() != start
                || row.end() != end
                || restarting.local_ordinal() < candidate.local_ordinal())
    }

    /// Check the full delta before publication. Route resets use no entry and
    /// never retain roll children. Any fresh row that still has its old arm can
    /// add a reset after the body, including in a route-only transaction.
    pub(crate) fn reentry_epoch_budget(
        &self,
        body: Option<(ScopeId, Option<usize>)>,
        routes: impl Iterator<Item = (ScopeId, u8)> + Clone,
    ) -> bool {
        let route_limit = routes
            .size_hint()
            .1
            .unwrap_or_else(|| routes.clone().count());
        let max_writes = route_limit.saturating_add(usize::from(body.is_some()));
        if max_writes == 0 || !self.has_borrow_epochs() {
            return true;
        }
        let body = match body {
            Some((scope, entry)) => {
                let Some(bounds) = self.reentry_scope_event_bounds(scope) else {
                    return false;
                };
                Some((scope, entry, bounds))
            }
            None => None,
        };
        let count = self.machine().event_program().footprint().roll_scope_count;
        for slot in 0..count {
            let (candidate, row) =
                crate::invariant_some(self.machine().roll_scope_row_by_slot(slot));
            let room = u64::MAX - self.roll_reentry_epoch(candidate);
            // The descriptor bounds the count by its u16 route-path length plus one.
            if room >= max_writes as u64 {
                continue;
            }
            let body_write = body.is_some_and(|(scope, entry, bounds)| {
                Self::epoch_contained(scope, bounds, candidate, row)
                    && !self
                        .preserved_roll_epoch(scope, candidate, row.start(), entry)
                        .and_then(|ancestor| {
                            self.machine().event_program().roll_scope_slot(ancestor)
                        })
                        // The descending completion loop has not yet consumed this credit.
                        .is_some_and(|credit_slot| credit_slot <= slot)
            });
            let mut writes = u64::from(body_write);
            let mut previous = None;
            for (route, old_arm) in routes.clone() {
                if self
                    .reentry_scope_event_bounds(route)
                    .is_some_and(|bounds| Self::epoch_contained(route, bounds, candidate, row))
                    && !body.is_some_and(|(scope, entry, _)| {
                        entry.is_some_and(|entry| {
                            self.roll_reentry_clears_route(scope, route, entry)
                        })
                    })
                {
                    // A reset removes all old selections in its completed arm.
                    // On this root-first path, all remaining rows lie in the
                    // same arm of each earlier scope. Thus an earlier row in
                    // such a run may reset, or a later one may reset, but only
                    // one of them can publish. The final row can always count.
                    if !previous.is_some_and(|(ancestor, arm)| {
                        self.route_scope_conflict_arm_for_scope(route, ancestor) == Some(arm)
                    }) {
                        writes += 1;
                    }
                    previous = Some((route, old_arm));
                }
            }
            if writes > room {
                return false;
            }
        }
        true
    }

    pub(crate) fn roll_reentry_epochs_available(
        &self,
        scope: ScopeId,
        entry: Option<usize>,
    ) -> bool {
        self.reentry_epoch_budget(Some((scope, entry)), core::iter::empty())
    }

    /// Copy existing scope completions for qualification without treating a
    /// raw admission result as the evidence for its own prerequisites.
    #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
    pub(crate) fn retained_roll_scopes(&self) -> std::vec::Vec<u16> {
        let mut scopes = std::vec::Vec::new();
        let mut slot = 0;
        while let Some((scope, _)) = self.machine().roll_scope_row_by_slot(slot) {
            let index = self.local_steps_len() + slot;
            if self.completed_event_words()[index / 32] & (1 << (index % 32)) != 0 {
                scopes.push(scope.local_ordinal());
            }
            slot += 1;
        }
        scopes
    }

    #[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
    pub(crate) fn credited_roll_scopes(&self) -> std::vec::Vec<u16> {
        let mut scopes = std::vec::Vec::new();
        if self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            == 0
        {
            return scopes;
        }
        let mut slot = 0;
        while let Some((scope, _)) = self.machine().roll_scope_row_by_slot(slot) {
            if self.completed_roll_credits(scope) != 0 {
                scopes.push(scope.local_ordinal());
            }
            slot += 1;
        }
        scopes
    }

    /// A parent restart consumes one completed visit of each independent child
    /// whose current progress is retained. Its sequential descendants restart
    /// with the new parent visit.
    pub(super) fn retain_reentry_completion(
        &mut self,
        restarting: ScopeId,
        entry: Option<usize>,
        retain_credit: bool,
    ) {
        let Some((start, end)) = self.reentry_scope_event_bounds(restarting) else {
            crate::invariant();
        };
        let credits = self
            .machine()
            .event_program()
            .footprint()
            .borrow_epoch_count
            != 0;
        let count = self.machine().event_program().footprint().roll_scope_count;
        for slot in (0..count).rev() {
            let (scope, range) = crate::invariant_some(self.machine().roll_scope_row_by_slot(slot));
            let preserved = if credits {
                self.preserved_roll_epoch(restarting, scope, range.start(), entry)
            } else {
                None
            };
            if let Some(ancestor) = preserved {
                if ancestor.same(scope) {
                    self.set_completed_roll_credits(scope, 0);
                }
                continue;
            }
            let contained = Self::epoch_contained(restarting, (start, end), scope, range);
            if contained
                && self
                    .machine()
                    .event_program()
                    .footprint()
                    .borrow_epoch_count
                    != 0
            {
                let index = self.roll_epoch_word_start() + 2 * slot;
                let epoch = crate::invariant_some(self.roll_reentry_epoch(scope).checked_add(1));
                #[cfg(any(kani, all(test, any(hibana_repo_tests, hibana_generated_protocols))))]
                self.record_completion_mutation();
                let words = crate::invariant_some(
                    self.completed_event_words_mut()[index..].first_chunk_mut(),
                );
                write_word_pair(words, epoch);
            }
            if scope.same(restarting) {
                if credits {
                    self.set_completed_roll_credits(scope, u64::from(retain_credit));
                }
                self.write_completion_bit(self.local_steps_len() + slot, true);
            } else if start <= range.start()
                && range.end() <= end
                && (range.start() != start
                    || range.end() != end
                    || restarting.local_ordinal() < scope.local_ordinal())
            {
                if credits {
                    self.set_completed_roll_credits(scope, 0);
                }
                self.write_completion_bit(self.local_steps_len() + slot, false);
            }
        }
    }

    /// End of the outermost retained visit that covers this prerequisite but
    /// not the incoming target. Every row from the prerequisite to this end
    /// has the same retained-completion justification and can be skipped.
    #[inline]
    pub(crate) fn retained_roll_predecessor_end(
        &self,
        predecessor: usize,
        target: usize,
    ) -> Option<usize> {
        // A new outgoing acceptance belongs to the current local visit. Only
        // a peer's already accepted incoming continuation can arrive late.
        if self.machine().event_program().footprint().roll_scope_count == 0 {
            return None;
        }
        if target > self.local_steps_len() {
            crate::invariant();
        }
        let mut retained_end = None;
        for scope in self.machine().event_program().roll_ancestors(predecessor) {
            let slot = crate::invariant_some(self.machine().event_program().roll_scope_slot(scope));
            let (_, range) = crate::invariant_some(self.machine().roll_scope_row_by_slot(slot));
            if !(range.start() <= target && target < range.end()) {
                let index = self.local_steps_len() + slot;
                if self.completed_event_words()[index / 32] & (1 << (index % 32)) != 0 {
                    retained_end =
                        Some(retained_end.map_or(range.end(), |end: usize| end.max(range.end())));
                }
            }
        }
        // Without an enclosing retained visit outside the target, its
        // direction cannot affect the answer. Decode it only for a match.
        retained_end.filter(|_| self.is_recv_at(target))
    }

    /// An earlier completed visit can keep a later receive enabled while an
    /// inner parallel region runs in the current visit. The region must be
    /// wholly inside that retained roll; independent siblings remain required.
    pub(crate) fn retained_roll_continuation_after(
        &self,
        index: usize,
        source: core::ops::Range<usize>,
    ) -> bool {
        if source.start >= source.end {
            return false;
        }
        let Some((event, direction)) = self.machine().event_program().operation_at(index) else {
            return false;
        };
        if direction != crate::global::role_program::RoleLocalDirection::Recv
            || !self.has_retained_roll_completion()
        {
            return false;
        }
        let program = self.program_ref();
        for marker in 0..program.source_scope_marker_count() {
            let Some((scope, start, end)) = program.source_roll_at(marker) else {
                continue;
            };
            if start > source.start
                || source.end > end
                || !program.source_precedes(end - 1, event.dense_ordinal())
            {
                continue;
            }
            let mut slot = 0;
            while let Some((candidate, _)) = self.machine().roll_scope_row_by_slot(slot) {
                if candidate.same(scope) {
                    let bit = self.local_steps_len() + slot;
                    if self.completed_event_words()[bit / 32] & (1 << (bit % 32)) != 0 {
                        return true;
                    }
                    break;
                }
                slot += 1;
            }
        }
        false
    }

    pub(crate) fn roll_has_retained_completion(&self, scope: ScopeId) -> bool {
        let slot = crate::invariant_some(self.machine().event_program().roll_scope_slot(scope));
        let index = self.local_steps_len() + slot;
        self.completed_event_words()[index / 32] & (1 << (index % 32)) != 0
    }

    pub(crate) fn has_retained_roll_completion(&self) -> bool {
        let count = self.machine().event_program().footprint().roll_scope_count;
        if count == 0 {
            return false;
        }
        let start = self.local_steps_len();
        let words = self.completed_event_words();
        (start..start + count).any(|index| words[index / 32] & (1 << (index % 32)) != 0)
    }
}
