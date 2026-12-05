use super::super::{
    EventCursor, PackedEventConflict, ScopeId, SendMeta, SendPreviewError, StateIndex,
    state_index_to_usize,
};
use crate::global::typestate::{EventArmView, EventCommitMeta, MessageSelector};

#[derive(Clone, Copy)]
struct SendPreviewRouteArm {
    lane: u8,
    scope: ScopeId,
    arm: u8,
}

struct SendPreviewDecisionContext<'a> {
    role: u8,
    target_label: u8,
    target_payload: crate::eff::EventPayload,
    preview_route_arm: &'a mut Option<SendPreviewRouteArm>,
    committed_arm_for_scope: &'a mut dyn FnMut(ScopeId) -> Option<u8>,
    preview_controller_arm_for_scope: &'a mut dyn FnMut(ScopeId) -> Option<u8>,
    selected_arm_for_scope: &'a mut dyn FnMut(ScopeId) -> Option<u8>,
    lane_for_contract_or_offer: &'a mut dyn FnMut(ScopeId, u8, crate::eff::EventPayload) -> u8,
}

impl EventCursor {
    fn send_preview_outbound_contract_matches(
        &self,
        idx: usize,
        selector: MessageSelector,
    ) -> bool {
        self.event_row_at(idx).is_some_and(|row| {
            row.direction() != crate::global::role_program::RoleLocalDirection::Recv
                && row.logical_role() == selector.role
                && row.atom().label == selector.label
                && row.atom().payload == selector.payload_kind
        })
    }

    fn send_preview_local_contract_lane_at(
        &self,
        idx: usize,
    ) -> Option<(u8, crate::eff::EventPayload, u8)> {
        if let Some(meta) = self.try_recv_meta_at(idx) {
            return Some((meta.label, meta.payload_kind, meta.lane));
        }
        if let Some(meta) = self.try_send_meta_at(idx) {
            return Some((meta.label, meta.payload_kind, meta.lane));
        }
        if let Some(meta) = self.try_local_meta_at(idx) {
            return Some((meta.label, meta.payload_kind, meta.lane));
        }
        None
    }

    #[inline(never)]
    fn send_preview_route_arm_contract_index(
        &self,
        scope_id: ScopeId,
        arm: u8,
        selector: MessageSelector,
    ) -> Option<usize> {
        let slot = self.route_scope_slot(scope_id)?;
        let row = self
            .machine()
            .event_program()
            .route_arm_event_row_by_slot(slot, arm)?;
        let mut completed = None;
        let mut idx = row.start();
        while idx < row.end() {
            if self.send_preview_outbound_contract_matches(idx, selector)
                && let Some(lane) = self.send_preview_lane_at(idx)
            {
                if !self.node_event_done_for_lane(idx, lane) {
                    return Some(idx);
                }
                if completed.is_none() {
                    completed = Some(idx);
                }
            }
            idx += 1;
        }
        completed
    }

    fn send_preview_is_at_controller_arm_entry(&self, scope_id: ScopeId, idx: usize) -> bool {
        let mut arm = 0u8;
        while arm <= 1 {
            if self
                .controller_arm_entry_by_arm(scope_id, arm)
                .is_some_and(|(entry, _)| state_index_to_usize(entry) == idx)
            {
                return true;
            }
            if arm == 1 {
                break;
            }
            arm += 1;
        }
        false
    }

    #[inline]
    pub(super) fn intrinsic_send_preview_controller_arm_entry_for_contract(
        &self,
        scope_id: ScopeId,
        target_label: u8,
        target_payload: crate::eff::EventPayload,
    ) -> Option<(u8, usize)> {
        let mut arm = 0u8;
        while arm <= 1 {
            if let Some((entry, _)) = self.controller_arm_entry_by_arm(scope_id, arm)
                && let entry_idx = state_index_to_usize(entry)
                && self
                    .send_preview_local_contract_lane_at(entry_idx)
                    .is_some_and(|(label, schema, _)| {
                        label == target_label && schema == target_payload
                    })
            {
                return Some((arm, entry_idx));
            }
            if arm == 1 {
                break;
            }
            arm += 1;
        }
        None
    }

    #[inline(never)]
    fn send_preview_selected_controller_index_for_contract(
        &self,
        scope_id: ScopeId,
        arm: u8,
        candidate: (usize, MessageSelector),
    ) -> Result<usize, SendPreviewError> {
        let (index, selector) = candidate;
        let target_label = selector.label;
        let target_payload = selector.payload_kind;
        // The indexed admission search already accounted for nested choices
        // and source predecessors. A resolver confirms its arm; it must not
        // replace that candidate with an earlier, inactive label occurrence.
        let selected_rows = self.route_scope_slot(scope_id).and_then(|slot| {
            self.machine()
                .event_program()
                .route_arm_event_row_by_slot(slot, arm)
        });
        if selected_rows.is_some_and(|rows| rows.start() <= index && index < rows.end())
            && self.send_preview_outbound_contract_matches(index, selector)
        {
            return Ok(index);
        }
        if let Some((entry, _)) = self.controller_arm_entry_by_arm(scope_id, arm) {
            let entry_idx = state_index_to_usize(entry);
            let Some((entry_label, entry_schema, _)) =
                self.send_preview_local_contract_lane_at(entry_idx)
            else {
                return Err(SendPreviewError::Invariant);
            };
            if self.send_preview_outbound_contract_matches(entry_idx, selector) {
                return Ok(entry_idx);
            }
            if let Some(idx) = self.send_preview_route_arm_contract_index(scope_id, arm, selector) {
                return Ok(idx);
            }
            if entry_label == target_label {
                return Err(SendPreviewError::PayloadMismatch {
                    expected: entry_schema,
                    actual: target_payload,
                });
            }
            return Err(SendPreviewError::LabelMismatch {
                expected: entry_label,
                actual: target_label,
            });
        }
        self.send_preview_route_arm_contract_index(scope_id, arm, selector)
            .ok_or(SendPreviewError::Invariant)
    }

    #[inline]
    fn send_preview_lane_at(&self, idx: usize) -> Option<u8> {
        if let Some(meta) = self.try_send_meta_at(idx) {
            Some(meta.lane)
        } else {
            self.try_local_meta_at(idx).map(|meta| meta.lane)
        }
    }

    #[inline]
    fn send_preview_selected_arm_for_scope_with_route(
        &self,
        scope_id: ScopeId,
        preview_route_arm: Option<SendPreviewRouteArm>,
        arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Option<u8> {
        if scope_id.is_none() {
            return None;
        }
        if let Some(preview) = preview_route_arm
            && preview.scope == scope_id
            && (preview.lane as usize) < self.logical_lane_count()
        {
            return Some(preview.arm);
        }
        arm_for_scope(scope_id)
    }

    fn route_scope_has_dynamic_resolver(&self, scope_id: ScopeId) -> bool {
        self.route_scope_resolver(scope_id).is_some()
    }

    fn send_preview_arm_for_scope_with_reentry_path(
        &self,
        scope: ScopeId,
        preview_route_arm: Option<SendPreviewRouteArm>,
        preview_conflict: PackedEventConflict,
        committed_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Option<u8> {
        if preview_route_arm.is_some_and(|preview| preview.scope == scope) {
            return preview_route_arm.map(|preview| preview.arm);
        }
        if let Some(committed_arm) = committed_arm_for_scope(scope) {
            if self
                .preview_conflict_arm(preview_conflict, scope)
                .is_some_and(|preview_arm| preview_arm != committed_arm)
                && self.reentrant_route_arm_event_row_done(
                    scope,
                    committed_arm,
                    committed_arm_for_scope,
                )
            {
                return None;
            }
            return Some(committed_arm);
        }
        selected_arm_for_scope(scope)
    }

    #[inline(never)]
    fn send_preview_route_scope_end_if_complete(
        &self,
        scope_id: ScopeId,
        preview_route_arm: Option<SendPreviewRouteArm>,
        arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Option<usize> {
        let arm = self.send_preview_selected_arm_for_scope_with_route(
            scope_id,
            preview_route_arm,
            arm_for_scope,
        )?;
        let mut selected_arm_for_scope = |scope| {
            self.send_preview_selected_arm_for_scope_with_route(
                scope,
                preview_route_arm,
                arm_for_scope,
            )
        };
        if !self.selected_route_arm_completes_scope(scope_id, arm, &mut selected_arm_for_scope) {
            return None;
        }
        self.route_scope_end_by_id(scope_id)
    }

    #[inline(never)]
    fn send_preview_apply_controller_route_decision_for_contract(
        &self,
        idx: &mut usize,
        scope_id: ScopeId,
        at_decision: bool,
        ctx: &mut SendPreviewDecisionContext<'_>,
    ) -> Result<(), SendPreviewError> {
        let at_arm_entry = self.send_preview_is_at_controller_arm_entry(scope_id, *idx);
        // Any independent send in the chosen arm can be its first operation.
        // A candidate away from the canonical entry still needs the resolver.
        let at_decision =
            at_arm_entry || at_decision || self.route_scope_has_dynamic_resolver(scope_id);
        if at_decision
            && self.route_scope_reentry(scope_id)
            && let Some(arm) = (ctx.committed_arm_for_scope)(scope_id)
            && let Some(lane) = self.send_preview_lane_at(*idx)
            && let Some(body) =
                self.complete_roll_body_scope_for_index(*idx, ctx.committed_arm_for_scope)
            && !self.route_scope_contained_in_roll_scope(scope_id, body)
        {
            // A child's fresh choice can target an unused arm, so the entry
            // need not itself be done. The completed reset body determines
            // which enclosing choice survives the new child visit.
            *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                lane,
                scope: scope_id,
                arm,
            });
            return Ok(());
        }
        if at_decision
            && self.route_scope_reentry(scope_id)
            && !self.route_scope_has_dynamic_resolver(scope_id)
            && let Some((arm, entry_idx)) = self
                .intrinsic_send_preview_controller_arm_entry_for_contract(
                    scope_id,
                    ctx.target_label,
                    ctx.target_payload,
                )
            && let Some(committed) = (ctx.committed_arm_for_scope)(scope_id)
            && committed != arm
            && self.reentrant_route_arm_event_row_done(
                scope_id,
                committed,
                ctx.committed_arm_for_scope,
            )
        {
            *idx = entry_idx;
            if let Some(lane) = self.send_preview_lane_at(*idx) {
                *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                    lane,
                    scope: scope_id,
                    arm,
                });
            }
            return Ok(());
        }
        if at_decision && let Some(selected) = (ctx.preview_controller_arm_for_scope)(scope_id) {
            let selected_idx = self.send_preview_selected_controller_index_for_contract(
                scope_id,
                selected,
                (
                    *idx,
                    crate::global::typestate::MessageSelector::new(
                        ctx.role,
                        ctx.target_label,
                        ctx.target_payload,
                    ),
                ),
            )?;
            if let Some(committed) = (ctx.committed_arm_for_scope)(scope_id)
                && committed != selected
                && !self.route_scope_reentry(scope_id)
            {
                return Err(SendPreviewError::Invariant);
            }
            *idx = selected_idx;
            if let Some(lane) = self.send_preview_lane_at(*idx) {
                *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                    lane,
                    scope: scope_id,
                    arm: selected,
                });
            }
        }
        if at_decision
            && ctx.preview_route_arm.is_none()
            && let Some((arm, entry_idx)) = self
                .intrinsic_send_preview_controller_arm_entry_for_contract(
                    scope_id,
                    ctx.target_label,
                    ctx.target_payload,
                )
        {
            if let Some(committed) = (ctx.committed_arm_for_scope)(scope_id)
                && committed != arm
                && !self.route_scope_reentry(scope_id)
            {
                return Err(SendPreviewError::Invariant);
            }
            *idx = entry_idx;
            if let Some(lane) = self.send_preview_lane_at(*idx) {
                *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                    lane,
                    scope: scope_id,
                    arm,
                });
            }
        }
        if at_decision
            && ctx.preview_route_arm.is_none()
            && let Some(arm) = self.route_arm_for_index(scope_id, *idx)
            && let Some(lane) = self.send_preview_lane_at(*idx)
        {
            *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                lane,
                scope: scope_id,
                arm,
            });
        }
        Ok(())
    }

    #[inline(never)]
    fn send_preview_apply_observer_route_decision_for_contract(
        &self,
        idx: &mut usize,
        scope_id: ScopeId,
        at_decision: bool,
        ctx: &mut SendPreviewDecisionContext<'_>,
    ) {
        if !at_decision {
            return;
        }
        let lane_wire =
            (ctx.lane_for_contract_or_offer)(scope_id, ctx.target_label, ctx.target_payload);
        let selected_arm = match (ctx.selected_arm_for_scope)(scope_id) {
            Some(arm) => Some(arm),
            None => (*ctx.preview_route_arm).and_then(|preview| {
                (preview.lane == lane_wire && preview.scope == scope_id).then_some(preview.arm)
            }),
        };
        if let Some(selected_arm) = selected_arm {
            *ctx.preview_route_arm = Some(SendPreviewRouteArm {
                lane: lane_wire,
                scope: scope_id,
                arm: selected_arm,
            });
            if let Some(entry_idx) = self.passive_observer_arm_entry_index(scope_id, selected_arm) {
                *idx = entry_idx;
            }
        }
    }

    #[inline(never)]
    fn send_preview_apply_route_decision_for_contract(
        &self,
        idx: &mut usize,
        ctx: &mut SendPreviewDecisionContext<'_>,
    ) -> Result<(), SendPreviewError> {
        // Follow the sealed ancestry from outside in. An outer selection may
        // relocate the candidate to another subtree; its processed ancestor
        // prefix stays the same, and the next row comes from the new chain.
        // This also avoids evaluating a resolver in an inactive child arm.
        for depth in 0..self.route_chain_bound() {
            let Some(scope_id) = self.send_preview_scope_at_depth_for_decision(*idx, depth) else {
                return Ok(());
            };
            let at_route_start = self
                .route_scope_rows(scope_id)
                .is_some_and(|region| *idx == region.start());
            let unlabeled =
                !self.is_send_at(*idx) && !self.is_recv_at(*idx) && !self.is_local_action_at(*idx);
            let at_decision = at_route_start || unlabeled;

            if self.contains_route_controller(scope_id)
                && self.machine().route_controller_role(scope_id) == ctx.role
            {
                self.send_preview_apply_controller_route_decision_for_contract(
                    idx,
                    scope_id,
                    at_decision,
                    ctx,
                )?;
            } else {
                self.send_preview_apply_observer_route_decision_for_contract(
                    idx,
                    scope_id,
                    at_decision,
                    ctx,
                );
            }
        }
        Err(SendPreviewError::Invariant)
    }

    #[inline(never)]
    fn send_preview_skip_non_sender_index(
        &self,
        idx: &mut usize,
        preview_route_arm: Option<SendPreviewRouteArm>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Result<bool, SendPreviewError> {
        if self.is_send_at(*idx) || self.is_local_action_at(*idx) {
            return Ok(false);
        }
        if let Some(recv_meta) = self.try_recv_meta_at(*idx)
            && let Ok(progress_step) =
                self.relocatable_resident_lane_step_at_index(*idx, recv_meta.lane as usize)
            && self.relocatable_step_done(progress_step)
        {
            *idx = state_index_to_usize(self.node_next_index_at(*idx));
            return Ok(true);
        }
        if let Some(region) = self.enclosing_route_scope_rows_at(*idx)
            && let Some(end) = self.send_preview_route_scope_end_if_complete(
                region.scope(),
                preview_route_arm,
                selected_arm_for_scope,
            )
        {
            *idx = end;
            return Ok(true);
        }
        Err(if self.try_recv_meta_at(*idx).is_some() {
            SendPreviewError::OutOfOrder
        } else {
            SendPreviewError::Invariant
        })
    }

    #[inline(never)]
    fn send_preview_meta_at_index(
        &self,
        role: u8,
        idx: usize,
        preview_route_arm: Option<SendPreviewRouteArm>,
    ) -> Result<SendMeta, SendPreviewError> {
        match self.logical_role_at(idx) {
            Some(actual) if actual != role => return Err(SendPreviewError::OutOfOrder),
            Some(_) => (),
            None => return Err(SendPreviewError::Invariant),
        }
        let mut current_meta = if self.is_local_action_at(idx) {
            let local = self
                .try_local_meta_at(idx)
                .ok_or(SendPreviewError::Invariant)?;
            local.into_send(role)
        } else {
            self.try_send_meta_at(idx)
                .ok_or(SendPreviewError::Invariant)?
        };
        if let Some(preview) = preview_route_arm {
            current_meta.route_scope = preview.scope;
            current_meta.selected_route_arm = Some(preview.arm);
        }
        Ok(current_meta)
    }

    #[inline(never)]
    fn send_preview_conflict_allows(
        &self,
        idx: usize,
        preview_route_arm: Option<SendPreviewRouteArm>,
        committed_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> bool {
        let preview_conflict = self.machine().event_conflict_for_index(idx);
        let mut arm_for_scope = |scope| {
            self.send_preview_arm_for_scope_with_reentry_path(
                scope,
                preview_route_arm,
                preview_conflict,
                committed_arm_for_scope,
                selected_arm_for_scope,
            )
        };
        self.event_conflict_row_allows_with_preview(
            preview_conflict,
            preview_conflict,
            &mut arm_for_scope,
        )
    }

    #[inline(never)]
    fn send_preview_step_for_contract(
        &self,
        idx: &mut usize,
        selector: crate::global::typestate::MessageSelector,
        preview_route_arm: Option<SendPreviewRouteArm>,
        committed_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
    ) -> Result<Option<(SendMeta, StateIndex)>, SendPreviewError> {
        let target_label = selector.label;
        let target_payload = selector.payload_kind;
        if !self.send_preview_conflict_allows(
            *idx,
            preview_route_arm,
            committed_arm_for_scope,
            selected_arm_for_scope,
        ) {
            *idx = state_index_to_usize(self.node_next_index_at(*idx));
            return Ok(None);
        }

        if self.send_preview_skip_non_sender_index(
            idx,
            preview_route_arm,
            selected_arm_for_scope,
        )? {
            return Ok(None);
        }

        let current_meta =
            self.send_preview_meta_at_index(selector.role, *idx, preview_route_arm)?;
        let progress_step = self
            .relocatable_resident_lane_step_at_index(*idx, current_meta.lane as usize)
            .map_err(|_| SendPreviewError::Invariant)?;
        let contract_matches =
            current_meta.label == target_label && current_meta.payload_kind == target_payload;
        if !contract_matches && self.relocatable_step_done(progress_step) {
            *idx = state_index_to_usize(self.node_next_index_at(*idx));
            return Ok(None);
        }

        if contract_matches {
            let mut committed = |scope, _view| committed_arm_for_scope(scope);
            if self.relocatable_step_done(progress_step)
                && !self.roll_reentry_event_allows_index(*idx, current_meta.lane, &mut committed)
            {
                *idx = state_index_to_usize(self.node_next_index_at(*idx));
                return Ok(None);
            }
            let preview_conflict = self.machine().event_conflict_for_index(*idx);
            let mut arm_for_scope = |scope, view| {
                if matches!(view, super::EventArmView::Committed) {
                    return committed_arm_for_scope(scope);
                }
                self.send_preview_arm_for_scope_with_reentry_path(
                    scope,
                    preview_route_arm,
                    preview_conflict,
                    committed_arm_for_scope,
                    selected_arm_for_scope,
                )
            };
            self.event_enabled_borrowing(
                *idx,
                EventCommitMeta::from(current_meta),
                selector.borrowed,
                &mut arm_for_scope,
            )
            .map_err(|error| match error {
                super::EventAdmissionError::OtherViewPending => SendPreviewError::OtherViewPending,
                super::EventAdmissionError::Invariant
                | super::EventAdmissionError::EntryViewUnavailable => SendPreviewError::Invariant,
                super::EventAdmissionError::HeldPredecessorPending
                    if selector.borrowed.peers.is_some()
                        && matches!(target_payload, crate::eff::EventPayload::Wire(_)) =>
                {
                    SendPreviewError::Unavailable
                }
                super::EventAdmissionError::PredecessorPending
                | super::EventAdmissionError::HeldPredecessorPending => {
                    SendPreviewError::OutOfOrder
                }
            })?;
            return Ok(Some((current_meta, StateIndex::from_usize(*idx))));
        }

        if let Some(region) = self.enclosing_route_scope_rows_at(*idx)
            && let Some(end) = self.send_preview_route_scope_end_if_complete(
                region.scope(),
                preview_route_arm,
                selected_arm_for_scope,
            )
        {
            *idx = end;
            return Ok(None);
        }

        if current_meta.label == target_label {
            Err(SendPreviewError::PayloadMismatch {
                expected: current_meta.payload_kind,
                actual: target_payload,
            })
        } else {
            Err(SendPreviewError::LabelMismatch {
                expected: current_meta.label,
                actual: target_label,
            })
        }
    }

    pub(crate) fn send_preview_meta_for_contract(
        &self,
        selector: crate::global::typestate::MessageSelector,
        committed_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        preview_controller_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        selected_arm_for_scope: &mut dyn FnMut(ScopeId) -> Option<u8>,
        lane_for_contract_or_offer: &mut dyn FnMut(ScopeId, u8, crate::eff::EventPayload) -> u8,
    ) -> Result<(SendMeta, StateIndex), SendPreviewError> {
        let target_label = selector.label;
        let target_payload = selector.payload_kind;
        let source = selector.borrowed.fragment.cloned().unwrap_or(0..usize::MAX);
        let indexed = self.machine().event_program().outbound_candidates(
            selector.role,
            selector.label,
            source,
        );
        let mut idx = match self.send_preview_start_for_contract(
            selector,
            indexed.clone(),
            committed_arm_for_scope,
        )? {
            Some(idx) => {
                // The indexed row was just admitted under this same immutable
                // cursor borrow. With no route, no callback or choice can
                // change its interpretation before returning its metadata.
                if !self.has_route_scopes() {
                    let meta = self.send_preview_meta_at_index(selector.role, idx, None)?;
                    if indexed.len() > 1
                        && self.has_parallel_send_contract(selector, meta.eff_index.dense_ordinal())
                    {
                        return Err(SendPreviewError::Unavailable);
                    }
                    return Ok((meta, StateIndex::from_usize(idx)));
                }
                idx
            }
            None if self.enclosing_route_scope_rows_at(self.index()).is_some() => self.index(),
            None => match self.first_pending_step_index() {
                Some(idx) => idx,
                None => self.index(),
            },
        };
        // The resolver may select any eligible alternative in the outer route.
        // Reject before calling it only when every eligible row has a live
        // duplicate in an opposite parallel arm.
        let shared_contract = indexed.len() > 1;
        if shared_contract {
            let candidates = self
                .send_preview_scope_at_depth_for_decision(idx, 0)
                .and_then(|scope| self.route_scope_rows(scope))
                .map_or(idx..idx + 1, |route| route.start()..route.end());
            let mut eligible = self
                .outbound_candidates(selector, indexed.filter(|row| candidates.contains(row)))
                .filter_map(|index| {
                    let row = crate::invariant_some(self.event_row_at(index));
                    let conflict = row.conflict();
                    let mut arms = |scope, view| match view {
                        EventArmView::Committed => committed_arm_for_scope(scope),
                        EventArmView::Preview => self.selected_arm_for_reentry_preview_conflict(
                            scope,
                            conflict,
                            committed_arm_for_scope,
                        ),
                    };
                    self.event_eligibility(row, ScopeId::none(), &mut arms)
                        .ok()
                        .map(|_| row.effect().dense_ordinal())
                });
            if let Some(first) = eligible.next()
                && self.has_parallel_send_contract(selector, first)
                && eligible.all(|event| self.has_parallel_send_contract(selector, event))
            {
                return Err(SendPreviewError::Unavailable);
            }
        }
        let mut preview_route_arm: Option<SendPreviewRouteArm> = None;

        {
            let mut route_decision = SendPreviewDecisionContext {
                role: selector.role,
                target_label,
                target_payload,
                preview_route_arm: &mut preview_route_arm,
                committed_arm_for_scope,
                preview_controller_arm_for_scope,
                selected_arm_for_scope,
                lane_for_contract_or_offer,
            };
            self.send_preview_apply_route_decision_for_contract(&mut idx, &mut route_decision)?;
        }

        let mut iter = 0usize;
        let bound = self.local_steps_len() + self.route_chain_bound();
        loop {
            iter += 1;
            if iter > bound {
                return Err(SendPreviewError::Invariant);
            }

            if let Some(result) = self.send_preview_step_for_contract(
                &mut idx,
                selector,
                preview_route_arm,
                committed_arm_for_scope,
                selected_arm_for_scope,
            )? {
                // An eligible alternative allowed resolution. Only the row
                // actually selected can authorize a whole send.
                if shared_contract
                    && self.has_parallel_send_contract(selector, result.0.eff_index.dense_ordinal())
                {
                    return Err(SendPreviewError::Unavailable);
                }
                return Ok(result);
            }
        }
    }
}
