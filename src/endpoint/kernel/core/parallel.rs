use super::{
    CommitEventRow, CommitRow, OperationKernel, PublicActiveOp, SendError, SendResult, Transport,
    commit_delta::CommitAdmission,
};
use crate::global::event_program::LocalEventRow;
use crate::{
    endpoint::carrier::OperationRegion,
    global::typestate::{EnabledEventCommit, EventAdmissionError, EventArmView, EventCommitMeta},
};

impl<'r, T: Transport + 'r> OperationKernel<'_, 'r, T> {
    pub(in crate::endpoint::kernel) fn borrowed_reentry_scope(
        &self,
        index: usize,
    ) -> Option<crate::global::const_dsl::ScopeId> {
        let (scope, epoch) = self.region.reentry()?;
        let current =
            self.progress
                .cursor
                .borrowed_roll_reentry_is_current(scope, epoch, &mut |scope| {
                    self.selected_arm_for_scope(scope)
                });
        (current
            && self
                .progress
                .cursor
                .roll_scope_complete_for_entry(scope, index, &mut |scope| {
                    self.selected_arm_for_scope(scope)
                }))
        .then_some(scope)
    }

    pub(super) fn operation_borrow<'b>(
        &self,
        bounds: &'b core::ops::Range<usize>,
        peers: &'b dyn Fn(u8) -> bool,
    ) -> crate::global::typestate::OperationBorrow<'b> {
        crate::global::typestate::OperationBorrow {
            fragment: (!self.region.is_whole()).then_some(bounds),
            peers: self.held.map(|_| peers),
        }
    }

    pub(crate) fn event_enabled(
        &self,
        index: usize,
        event: EventCommitMeta,
        arms: &mut dyn FnMut(crate::global::const_dsl::ScopeId, EventArmView) -> Option<u8>,
    ) -> Result<EnabledEventCommit, EventAdmissionError> {
        let enabled = self.event_enabled_before_entry(index, event, arms)?;
        self.admit_enabled_entry_views(index, event, enabled)
    }

    fn event_enabled_before_entry(
        &self,
        index: usize,
        mut event: EventCommitMeta,
        arms: &mut dyn FnMut(crate::global::const_dsl::ScopeId, EventArmView) -> Option<u8>,
    ) -> Result<EnabledEventCommit, EventAdmissionError> {
        event.body_reentry = self
            .borrowed_reentry_scope(index)
            .unwrap_or_else(crate::global::const_dsl::ScopeId::none);
        let held = self.held;
        let actor = self.public_header.actor();
        let borrowed = |role| held.is_some_and(|views| views.contains(actor, role));
        self.progress.cursor.event_enabled_borrowing(
            index,
            event,
            self.operation_borrow(&self.region.bounds(), &borrowed),
            arms,
        )
    }

    /// Admission for a send that can prepare a commit in this actor borrow.
    /// Retain the checked entry scope until the commit planner consumes it.
    pub(super) fn admit_send_event(
        &self,
        index: usize,
        event: EventCommitMeta,
        arms: &mut dyn FnMut(crate::global::const_dsl::ScopeId, EventArmView) -> Option<u8>,
    ) -> Result<CommitAdmission, EventAdmissionError> {
        let enabled = self.event_enabled_before_entry(index, event, arms)?;
        self.check_event_commit_entry(Self::entry_row(event, enabled), enabled)
            .map_err(|error| {
                // A program without entry custody used to classify a failure
                // at commit preparation, which exposes a phase invariant.
                if self.entry_custody_admission_required() {
                    error
                } else {
                    EventAdmissionError::Invariant
                }
            })
    }

    fn entry_custody_admission_required(&self) -> bool {
        self.context.program.has_actor_bindings() || self.progress.cursor.has_borrow_epochs()
    }

    fn entry_row(event: EventCommitMeta, enabled: EnabledEventCommit) -> CommitEventRow {
        CommitEventRow::new(
            event.eff_index,
            event.label,
            event.origin,
            CommitRow::new(event.scope, event.route_arm, event.lane),
            enabled.progress_step(),
        )
    }

    fn admit_enabled_entry_views(
        &self,
        index: usize,
        event: EventCommitMeta,
        enabled: crate::global::typestate::EnabledEventCommit,
    ) -> Result<
        crate::global::typestate::EnabledEventCommit,
        crate::global::typestate::EventAdmissionError,
    > {
        // Image validation proves that a nondelegated program has no entry
        // resources. With no borrow epochs either, this preflight cannot fail.
        if !self.entry_custody_admission_required() {
            return Ok(enabled);
        }
        // An incoming/local preview may wait for an existing receipt. An
        // outgoing preview must already have its entry resources: borrowing
        // this branch cannot perform the earlier return needed by that send.
        match self.preflight_roll_entry_views(Some(Self::entry_row(event, enabled))) {
            Ok(_) => {}
            Err(
                crate::global::typestate::EventAdmissionError::OtherViewPending
                | crate::global::typestate::EventAdmissionError::PredecessorPending
                | crate::global::typestate::EventAdmissionError::HeldPredecessorPending,
            ) if self.operation.public_active_op == PublicActiveOp::Offer
                && !self.progress.cursor.is_send_at(index) => {}
            Err(error) => return Err(error),
        }
        Ok(enabled)
    }

    pub(crate) fn event_eligibility(
        &self,
        row: LocalEventRow,
        arms: &mut dyn FnMut(crate::global::const_dsl::ScopeId, EventArmView) -> Option<u8>,
    ) -> Result<crate::global::typestate::EnabledEventCommit, crate::global::typestate::EventBlocker>
    {
        let body_reentry = self
            .borrowed_reentry_scope(row.index())
            .unwrap_or_else(crate::global::const_dsl::ScopeId::none);
        self.progress
            .cursor
            .event_eligibility(row, body_reentry, arms)
    }

    /// Search needs admission, not the expensive classification of why a
    /// rejected candidate waits. Both paths share the same custody preflight.
    pub(in crate::endpoint::kernel) fn enabled_candidate(
        &self,
        row: LocalEventRow,
        arms: &mut dyn FnMut(crate::global::const_dsl::ScopeId, EventArmView) -> Option<u8>,
    ) -> Option<crate::global::typestate::EnabledEventCommit> {
        let enabled = self.event_eligibility(row, arms).ok()?;
        self.admit_enabled_entry_views(row.index(), row.commit_meta(), enabled)
            .ok()
    }

    pub(crate) fn has_other_active_operations(&self) -> bool {
        // This admission check runs before a fresh borrow starts, rather than
        // in the transport poll loop. Forgotten children cannot be overwritten
        // when Rust permits the parent borrow to end without running Drop.
        self.lanes
            .lanes()
            .zip(self.operations)
            .any(|(lane, operation)| {
                !core::ptr::eq(operation.state.get(), self.operation)
                // SAFETY: the common cursor borrow excludes another mutable
                // kernel, and the current operation cell was excluded above.
                && unsafe { (*operation.state.get()).public_active_op } != PublicActiveOp::Idle
                && self.owns_lane(lane)
            })
    }

    pub(crate) fn permits_event(&self, index: usize) -> bool {
        self.progress
            .cursor
            .event_row_at(index)
            .is_some_and(|row| self.region.contains(row.effect().dense_ordinal()))
    }

    pub(crate) fn owns_lane(&self, lane: usize) -> bool {
        if self.region.is_whole() {
            return true;
        }
        self.progress
            .cursor
            .parallel_borrow_owns_lane(self.region.mask(), lane)
    }

    fn arm_lane(&self, source: core::ops::Range<usize>) -> Option<usize> {
        if source.is_empty() {
            return None;
        }
        let cursor = &self.progress.cursor;
        let first = cursor.source_effect_start(source.start);
        for index in first..cursor.local_steps_len() {
            let row = cursor.event_row_at(index)?;
            if row.effect().dense_ordinal() >= source.end {
                break;
            }
            if row.logical_role() == self.public_header.role() {
                return Some(usize::from(row.atom().lane));
            }
        }
        None
    }

    /// Completion retires a nonrepeating arm for this view. An arm with
    /// reentry can still take part in the enclosing fork after a visit ends.
    fn parallel_arm_has_work(&self, source: core::ops::Range<usize>) -> bool {
        let cursor = &self.progress.cursor;
        let role = self.public_header.role();
        if !cursor.is_view_complete(role, source.clone(), false, &mut |scope| {
            self.selected_arm_for_scope(scope)
        }) {
            return true;
        }
        let first = cursor.source_effect_start(source.start);
        let end = cursor.source_effect_start(source.end);
        (first..end).any(|index| {
            let row = crate::invariant_some(cursor.event_row_at(index));
            row.logical_role() == role
                && !self
                    .context
                    .program
                    .source_nonrepeating(row.effect().dense_ordinal())
        })
    }

    pub(in crate::endpoint::kernel) fn view_event_is_enabled(
        &self,
        index: usize,
        previews: &mut dyn FnMut(crate::global::const_dsl::ScopeId) -> Option<u8>,
    ) -> bool {
        let Some(row) = self.progress.cursor.event_row_at(index) else {
            return false;
        };
        if row.logical_role() != self.public_header.role()
            || !self.region.contains(row.effect().dense_ordinal())
        {
            return false;
        }
        let conflict = row.conflict();
        self.enabled_candidate(row, &mut |scope, view| match view {
            EventArmView::Committed => self.selected_arm_for_scope(scope),
            EventArmView::Preview => {
                previews(scope).or_else(|| self.selected_arm_for_recv_event(conflict, scope, view))
            }
        })
        .is_some()
    }

    fn view_event_admission(
        &self,
        row: LocalEventRow,
        previews: &mut dyn FnMut(crate::global::const_dsl::ScopeId) -> Option<u8>,
    ) -> Result<(), EventAdmissionError> {
        let conflict = row.conflict();
        self.event_enabled(
            row.index(),
            row.commit_meta(),
            &mut |scope, view| match view {
                // A fresh preview can select another arm, but cannot
                // change which arm completed the preceding roll visit.
                EventArmView::Committed => self.selected_arm_for_scope(scope),
                EventArmView::Preview => previews(scope)
                    .or_else(|| self.selected_arm_for_recv_event(conflict, scope, view)),
            },
        )
        .map(|_| ())
    }

    fn parallel_region_covers_frontier(
        &self,
        source: core::ops::Range<usize>,
        reentry: Option<crate::global::const_dsl::ScopeId>,
        previews: &mut dyn FnMut(crate::global::const_dsl::ScopeId) -> Option<u8>,
    ) -> bool {
        let mut inside = false;
        // Repeating a completed group and taking its sequential continuation
        // are alternatives. Independent siblings still belong to the frontier.
        for index in 0..self.progress.cursor.local_steps_len() {
            let Some(row) = self.progress.cursor.event_row_at(index) else {
                continue;
            };
            let event = row.effect().dense_ordinal();
            if row.logical_role() != self.public_header.role() || !self.region.contains(event) {
                continue;
            }
            let in_group = source.contains(&event);
            // Once one row witnesses the group, only outside admissions can
            // change this frontier decision.
            if inside && in_group {
                continue;
            }
            let admission = self.view_event_admission(row, previews);
            // A borrow performs no operation. This view can borrow its next
            // fragment while another held view supplies its prefix; the send
            // or receive still waits for that prefix through event_enabled.
            if !matches!(
                admission,
                Ok(())
                    | Err(
                        crate::global::typestate::EventAdmissionError::OtherViewPending
                            | crate::global::typestate::EventAdmissionError::HeldPredecessorPending
                    )
            ) {
                continue;
            }
            if in_group {
                inside = true;
            } else if admission.is_err()
                && self.context.program.source_precedes(source.end - 1, event)
            {
                // A later operation waiting on another view (including the
                // return of that view) cannot compete with its own parallel prefix.
                continue;
            } else if !self.progress.cursor.completed_roll_alternative_to(
                index,
                source.start,
                &mut |scope| self.selected_arm_for_scope(scope),
            ) && !reentry.is_some_and(|scope| {
                // A completed origin lets this group start a fresh visit.
                // Old child visits can still expose its sequential tail;
                // those operations wait for this group's new join. They are
                // alternatives to restarting, not independent siblings that
                // must be included in the borrowed frontier.
                self.context.program.roll_precedes(scope, event)
                    || self.context.program.source_precedes(source.end - 1, event)
            }) && !self
                .progress
                .cursor
                .retained_roll_continuation_after(index, source.clone())
            {
                return false;
            }
        }
        inside
    }

    /// Flatten associative local parallel composition. A foreign suffix adds
    /// no operation to this view; local sequential tails and enclosing rolls
    /// retain their own execution boundary.
    fn associative_parallel_at(&self, region: OperationRegion) -> Option<(usize, usize, usize)> {
        let bounds = region.bounds();
        let program = self.context.program;
        for marker in program.source_markers_at(bounds.start) {
            if let Some((_, start, end)) = program.source_roll_at(marker)
                && start == bounds.start
                && end <= bounds.end
                && self.arm_lane(end..bounds.end).is_none()
            {
                return None;
            }
        }
        for marker in program.source_markers_at(bounds.start) {
            let Some((start, split, end)) = program.source_parallel_at(marker) else {
                continue;
            };
            if start != bounds.start || end > bounds.end || self.arm_lane(end..bounds.end).is_some()
            {
                continue;
            }
            return Some((start, split, end));
        }
        None
    }

    pub(crate) fn split_parallel(&mut self, regions: &mut [OperationRegion]) -> SendResult<()> {
        if let Some(fault) = self.session_fault() {
            return Err(SendError::SessionFault(fault));
        }
        if regions.is_empty()
            || self.operation.public_active_op != PublicActiveOp::Idle
            || self.has_other_active_operations()
        {
            return Err(SendError::PhaseInvariant);
        }
        let multiple = regions.len() > 1;
        let ((start, split, end), origin, left, right) = {
            let mut previews = self.preview_queries();
            let mut repeated = None;
            let mut waiting_continuation = None;
            let current =
                (0..self.context.program.source_scope_marker_count()).find_map(|marker| {
                    let (start, split, end) = self.context.program.source_parallel_at(marker)?;
                    if let Some((parent, (first, finish))) = waiting_continuation {
                        if start >= finish {
                            return Some(parent);
                        }
                        if start <= first || end > finish || self.arm_lane(first..start).is_none() {
                            return None;
                        }
                    }
                    let parent = self.region.bounds();
                    if start < parent.start || end > parent.end {
                        return None;
                    }
                    // A materialized preview already owns an input. Choose
                    // among groups that can retain it, before preferring a
                    // forward group to restarting the completed roll.
                    if self
                        .operation
                        .public_route_branch
                        .as_ref()
                        .is_some_and(|branch| {
                            branch.offered_frame.is_some()
                                && !(start..end)
                                    .contains(&branch.branch_meta.eff_index.dense_ordinal())
                        })
                    {
                        return None;
                    }
                    let left = self.arm_lane(start..split);
                    let right = self.arm_lane(split..end);
                    if (left.is_none() && right.is_none())
                        || (multiple && (left.is_none() || right.is_none()))
                    {
                        // A source par with only one local arm introduces no
                        // local fork. Explicit one-fragment borrows can retain
                        // it; a multi-fragment borrow looks through it. All
                        // candidates still have to cover the current frontier.
                        return None;
                    }
                    let origin = self
                        .region
                        .reentry()
                        .filter(|&(scope, epoch)| {
                            self.progress.cursor.borrowed_roll_reentry_is_current(
                                scope,
                                epoch,
                                &mut |scope| self.selected_arm_for_scope(scope),
                            )
                        })
                        .or_else(|| {
                            self.progress.cursor.completed_parallel_reentry(
                                start,
                                end,
                                &mut |scope, view| match view {
                                    EventArmView::Committed => self.selected_arm_for_scope(scope),
                                    EventArmView::Preview => previews(scope)
                                        .or_else(|| self.selected_arm_for_scope(scope)),
                                },
                            )
                        });
                    let candidate = ((start, split, end), origin, left, right);
                    // Classify completed repetitions before comparing enabled groups.
                    if origin.is_some() && repeated.is_some() {
                        return None;
                    }
                    if !self.parallel_region_covers_frontier(
                        start..end,
                        origin.map(|(scope, _)| scope),
                        &mut previews,
                    ) {
                        return None;
                    }
                    if origin.is_none() {
                        if multiple && waiting_continuation.is_none() {
                            let remaining = match (
                                self.parallel_arm_has_work(start..split),
                                self.parallel_arm_has_work(split..end),
                            ) {
                                (true, false) => Some((start, split)),
                                (false, true) => Some((split, end)),
                                _ => None,
                            };
                            if let Some(remaining) = remaining {
                                // A local sequential prefix separates a new
                                // fork from this partially completed group.
                                waiting_continuation = Some((candidate, remaining));
                                return None;
                            }
                        }
                        Some(candidate)
                    } else {
                        repeated = Some(candidate);
                        None
                    }
                });
            current
                .or_else(|| waiting_continuation.map(|(group, _)| group))
                .or(repeated)
                .ok_or(SendError::PhaseInvariant)?
        };

        // Preserve the current forward group before choosing an alternative
        // restart. Scope selection precedes width checks and borrow issuance.
        if left.is_some() && left == right {
            return Err(SendError::PhaseInvariant);
        }
        let mut count = 0;
        for (start, end, lane) in [(start, split, left), (split, end, right)] {
            if let Some(lane) = lane {
                let slot = regions.get_mut(count).ok_or(SendError::PhaseInvariant)?;
                *slot =
                    OperationRegion::parallel(start, end, lane).ok_or(SendError::PhaseInvariant)?;
                count += 1;
            }
        }
        if count == 0 {
            return Err(SendError::PhaseInvariant);
        }
        let mut index = 0;
        while index < count {
            let Some((start, split, end)) = self.associative_parallel_at(regions[index]) else {
                index += 1;
                continue;
            };
            match (self.arm_lane(start..split), self.arm_lane(split..end)) {
                (Some(left), Some(right)) => {
                    if count == regions.len() {
                        return Err(SendError::PhaseInvariant);
                    }
                    regions.copy_within(index + 1..count, index + 2);
                    regions[index] = OperationRegion::parallel(start, split, left)
                        .ok_or(SendError::PhaseInvariant)?;
                    regions[index + 1] = OperationRegion::parallel(split, end, right)
                        .ok_or(SendError::PhaseInvariant)?;
                    count += 1;
                }
                (Some(lane), None) => {
                    regions[index] = OperationRegion::parallel(start, split, lane)
                        .ok_or(SendError::PhaseInvariant)?;
                }
                (None, Some(lane)) => {
                    regions[index] = OperationRegion::parallel(split, end, lane)
                        .ok_or(SendError::PhaseInvariant)?;
                }
                (None, None) => return Err(SendError::PhaseInvariant),
            }
        }
        if count != regions.len() {
            return Err(SendError::PhaseInvariant);
        }
        for (index, region) in regions.iter().enumerate() {
            if regions[..index]
                .iter()
                .any(|previous| previous.lane(0) == region.lane(0))
            {
                return Err(SendError::PhaseInvariant);
            }
        }
        for region in regions.iter_mut() {
            let source = region.bounds();
            let mask = self
                .progress
                .cursor
                .parallel_borrow_mask(self.public_header.role(), source.start, source.end)
                .ok_or(SendError::PhaseInvariant)?;
            region.bind_mask(mask);
        }
        for region in regions.iter_mut() {
            region.bind_reentry(origin);
        }
        self.move_parked_branch_to_parallel_borrow(regions)?;
        Ok(())
    }

    /// A parked preview belongs to the fragment containing its exact first
    /// event, which need not be the parent's primary operation slot. Move its
    /// existing I/O owner; never clone a frame, choice or protocol cursor.
    fn move_parked_branch_to_parallel_borrow(
        &mut self,
        regions: &[OperationRegion],
    ) -> SendResult<()> {
        if self.operation.public_route_branch.is_none() {
            return Ok(());
        }
        let branch = self
            .operation
            .public_route_branch
            .as_ref()
            .ok_or(SendError::PhaseInvariant)?;
        let event = branch.branch_meta.eff_index.dense_ordinal();
        let Some(region) = regions.iter().find(|region| region.contains(event)) else {
            if branch.offered_frame.is_some() {
                return Err(SendError::PhaseInvariant);
            }
            // A parked preview can name a completed roll's alternative to
            // this continuation. Scope/frontier admission already validated
            // the borrow. Keep a frame-free preview with its parent; these
            // fragments do not commit the alternative. Materialized input
            // must still belong to a borrowed fragment and cannot be stranded.
            return Ok(());
        };
        let slot = crate::invariant_some(self.lanes.slot(region.lane(0)));
        let target = crate::invariant_some(self.operations.get(slot));
        let target = target.state.get();
        if core::ptr::eq(target, self.operation) {
            return Ok(());
        }
        // SAFETY: the common cursor borrow excludes another kernel. Admission
        // rejected every other active operation in this parent region, and the
        // exclusive parent borrow excludes child futures and payload borrows.
        // The distinct target slot belongs to one of the validated fragments.
        let target = unsafe { &mut *target };
        if target.public_active_op != PublicActiveOp::Idle || target.public_route_branch.is_some() {
            return Err(SendError::PhaseInvariant);
        }
        core::mem::swap(self.operation, target);
        Ok(())
    }

    pub(crate) fn finish_parallel(
        &mut self,
        waiters: &mut crate::endpoint::carrier::WaiterTransfer,
    ) {
        if self.region.is_whole() {
            crate::invariant();
        }
        self.clear_endpoint_waiter(waiters);
        if !self.projection_complete() || self.operation.public_active_op != PublicActiveOp::Idle {
            self.poison_session(crate::rendezvous::SessionFaultKind::EndpointDropped);
        }
        self.finish_operation_io();
    }
}
