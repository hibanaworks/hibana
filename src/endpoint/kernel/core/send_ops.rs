use super::{
    CursorInvariantError, OperationKernel, PendingSendIo, Poll, PreparedCommitDelta,
    SendCommitOutcome, SendCommitPlan, SendCommitProof, SendError, SendMeta, SendResult,
    SendRouteAuthority, SendRuntimeDesc, StateIndex, Transport, ids, lane_port,
};
use crate::global::typestate::state_index_to_usize;

mod revalidate;
mod route_evidence;

impl<'r, T> OperationKernel<'_, 'r, T>
where
    T: Transport + 'r,
{
    #[inline(never)]
    fn build_send_progress_commit_plan(
        &mut self,
        preview_cursor_index: Option<StateIndex>,
        meta: SendMeta,
        route_authority: SendRouteAuthority,
    ) -> SendResult<PreparedCommitDelta> {
        if !self.region.contains(meta.eff_index.dense_ordinal()) {
            return Err(SendError::PhaseInvariant);
        }
        let preview_idx = match preview_cursor_index {
            Some(index) => state_index_to_usize(index),
            None => self.progress.cursor.index(),
        };
        let preview_conflict = self.progress.cursor.event_conflict_for_index(preview_idx);
        let route_rows = match route_authority {
            SendRouteAuthority::None => super::SelectedRouteCommitRowsRef::EMPTY,
            SendRouteAuthority::Direct { lane } => {
                let selected_routes = self.build_send_selected_route_rows(preview_idx, meta)?;
                if lane != meta.lane || selected_routes.selected_lane() != Some(lane) {
                    return Err(SendError::PhaseInvariant);
                }
                selected_routes
            }
            SendRouteAuthority::MaterializedBranch => {
                self.build_send_selected_route_rows(preview_idx, meta)?
            }
        };
        let mut selected_arm = |scope, view| {
            if matches!(view, crate::global::typestate::EventArmView::Committed) {
                return self.selected_arm_for_scope(scope);
            }
            if let Some(arm) = route_rows.arm_for_scope(&self.progress.cursor, scope) {
                return Some(arm);
            }
            if scope == meta.route_scope {
                meta.selected_route_arm
            } else {
                let mut committed = |candidate| self.selected_arm_for_scope(candidate);
                self.progress
                    .cursor
                    .selected_arm_for_reentry_preview_conflict(
                        scope,
                        preview_conflict,
                        &mut committed,
                    )
            }
        };
        let admission = match self.admit_send_event(
            preview_idx,
            crate::global::typestate::EventCommitMeta::from(meta),
            &mut selected_arm,
        ) {
            Ok(admission) => admission,
            Err(_) => return Err(SendError::PhaseInvariant),
        };
        let enabled = admission.enabled();
        let current_route_scope = meta.route_scope;
        let current_route_arm = meta.selected_route_arm;
        let reentry_cursor = self
            .progress
            .cursor
            .send_reentry_cursor_step(meta, |scope| {
                if let Some(arm) = route_rows.arm_for_scope(&self.progress.cursor, scope) {
                    return Some(arm);
                }
                if scope == current_route_scope {
                    return current_route_arm;
                }
                let mut committed = |candidate| self.selected_arm_for_scope(candidate);
                self.progress
                    .cursor
                    .selected_arm_for_reentry_preview_conflict(
                        scope,
                        preview_conflict,
                        &mut committed,
                    )
            });
        let delta = super::CommitDelta::from_meta(
            meta,
            route_rows,
            enabled.cursor_after(),
            enabled.progress_step(),
        )
        .with_lane_relocation(reentry_cursor);
        let delta = match self.prepare_admitted_event_commit_delta(delta, admission) {
            Ok(delta) => delta,
            Err(CursorInvariantError::INVARIANT) => return Err(SendError::PhaseInvariant),
        };
        Ok(delta)
    }

    #[inline(never)]
    fn publish_send_progress_commit_plan(
        &mut self,
        plan: PreparedCommitDelta,
        transfer: Option<crate::endpoint::transfer::EndpointTransfer>,
    ) {
        let (committed, owner) =
            self.commit_prepared_delta(plan, transfer.map(super::PreparedViewCommit::Retire));
        if owner.is_some() {
            crate::invariant();
        }
        self.commit_send_route_evidence_delta(&committed);
        self.emit_send_after_transport_event(&committed);
    }

    #[inline(never)]
    fn build_send_commit_plan(
        &mut self,
        preview_cursor_index: Option<StateIndex>,
        meta: SendMeta,
        route_authority: SendRouteAuthority,
    ) -> SendResult<SendCommitPlan<'r>> {
        let progress =
            self.build_send_progress_commit_plan(preview_cursor_index, meta, route_authority)?;
        Ok(SendCommitPlan {
            proof: SendCommitProof {
                transfer: None,
                progress,
                _borrow: core::marker::PhantomData,
            },
        })
    }

    #[inline(never)]
    fn preflight_send_descriptor(
        &self,
        meta: SendMeta,
        descriptor: SendRuntimeDesc,
    ) -> SendResult<()> {
        if meta.origin.is_session()
            || descriptor.logical_label() != meta.label
            || descriptor.frame_label() != crate::transport::FrameLabel::new(meta.frame_label)
        {
            Err(SendError::PhaseInvariant)
        } else {
            Ok(())
        }
    }

    #[inline(never)]
    fn begin_send_transport(
        &mut self,
        preview_cursor_index: Option<StateIndex>,
        meta: SendMeta,
        payload: Option<lane_port::SendInput>,
        route_authority: SendRouteAuthority,
    ) -> SendResult<PendingSendIo<'r>> {
        let payload = payload.ok_or(SendError::PhaseInvariant)?;
        let transfer = match (&payload, meta.payload_kind) {
            (lane_port::SendInput::Payload(_), crate::eff::EventPayload::Wire(_)) => None,
            (
                lane_port::SendInput::Endpoint(transfer),
                crate::eff::EventPayload::Endpoint(role),
            ) => {
                self.reserve_transfer_out(*transfer, role)?;
                Some(*transfer)
            }
            _ => return Err(SendError::PhaseInvariant),
        };
        // Reserve the owned payload before the final entry/commit checks.
        // No callback or semantic progress occurs before its first I/O poll.
        let mut commit_plan =
            self.build_send_commit_plan(preview_cursor_index, meta, route_authority)?;
        commit_plan.proof.transfer = transfer;
        let port = self.port_for_lane(meta.lane as usize);
        let lane = port.lane();
        let carrier = if meta.peer == self.public_header.role() {
            lane_port::SendCarrier::Local
        } else {
            lane_port::SendCarrier::Transport
        };
        let transport = lane_port::PendingSend::new(
            payload,
            crate::transport::SendMeta {
                eff_index: meta.eff_index,
                logical_label: crate::transport::LogicalLabel::new(meta.label),
                frame_label: crate::transport::FrameLabel::new(meta.frame_label),
                target_role: meta.peer,
                lane: lane.as_wire(),
            },
            carrier,
        );
        Ok(PendingSendIo {
            lane,
            transport,
            commit_plan: Some(commit_plan),
        })
    }

    #[inline(never)]
    fn validate_send_payload(
        &mut self,
        meta: SendMeta,
        descriptor: SendRuntimeDesc,
        preview_cursor_index: Option<StateIndex>,
        route_authority: SendRouteAuthority,
    ) -> SendResult<()> {
        self.preflight_send_descriptor(meta, descriptor)?;

        let preview_idx = match preview_cursor_index {
            Some(index) => state_index_to_usize(index),
            None => self.progress.cursor.index(),
        };
        self.verify_send_route_authority(
            &meta,
            descriptor.logical_label(),
            preview_idx,
            route_authority,
        )?;

        Ok(())
    }

    #[inline(never)]
    pub(crate) fn poll_send_init(
        &mut self,
        descriptor: SendRuntimeDesc,
        meta: SendMeta,
        preview_cursor_index: Option<StateIndex>,
        route_authority: SendRouteAuthority,
        payload: Option<lane_port::SendInput>,
    ) -> SendResult<PendingSendIo<'r>> {
        if descriptor.frame_label() != crate::transport::FrameLabel::new(meta.frame_label) {
            return Err(SendError::PhaseInvariant);
        }
        self.validate_send_payload(meta, descriptor, preview_cursor_index, route_authority)?;
        self.begin_send_transport(preview_cursor_index, meta, payload, route_authority)
    }

    /// The current poll has already validated this plan under the actor lease.
    /// Callback-driven retirements are the only way to change its admission
    /// facts while that lease is held. Session faults can also be published
    /// without a local retirement.
    pub(in crate::endpoint::kernel) fn revalidate_send_after_callback(
        &mut self,
        pending: &mut PendingSendIo<'r>,
    ) -> Poll<SendResult<()>> {
        let retired = self.reconcile_retirements();
        if !retired && self.session_fault().is_none() {
            return Poll::Ready(Ok(()));
        }
        self.revalidate_send(pending)
    }

    #[inline(never)]
    pub(crate) fn revalidate_send(
        &mut self,
        pending: &mut PendingSendIo<'r>,
    ) -> Poll<SendResult<()>> {
        let lane_idx = pending.lane_idx();
        self.reconcile_retirements();
        if let Some(kind) = self.session_fault() {
            lane_port::cancel_send_outgoing(
                &mut pending.transport,
                self.port_for_lane(lane_idx),
                self.context.sid,
            );
            return Poll::Ready(Err(SendError::SessionFault(kind)));
        }
        let admission = match pending.commit_plan.as_mut() {
            Some(plan) => self.revalidate_pending_send(plan),
            None => Poll::Ready(Err(SendError::PhaseInvariant)),
        };
        match admission {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Err(error)) => {
                lane_port::cancel_send_outgoing(
                    &mut pending.transport,
                    self.port_for_lane(lane_idx),
                    self.context.sid,
                );
                return Poll::Ready(Err(error));
            }
            Poll::Ready(Ok(())) => (),
        }
        Poll::Ready(Ok(()))
    }

    #[inline(never)]
    fn poll_send_transport(
        &mut self,
        pending: &mut PendingSendIo<'r>,
        cx: &mut core::task::Context<'_>,
    ) -> Poll<SendResult<()>> {
        let lane_idx = pending.lane_idx();
        let lane_wire = pending.lane_wire();
        let prepared = &crate::invariant_some(pending.commit_plan.as_ref())
            .proof
            .progress;
        let event = crate::invariant_some(prepared.event());
        let observation = crate::observe::events::send_poll(
            self.progress.cursor.role(),
            self.public_header.role(),
            self.context.sid.raw(),
            prepared.body_reentry(),
            event.eff_index().dense_ordinal() as u16,
        );
        // This interval includes scratch contention, user encoding, revalidation,
        // and the SEND_POLL observer. The I/O call replaces the marker before
        // entering the transport, and its answer supersedes the marker.
        pending.transport.begin_pretransport();
        let transport_poll = lane_port::poll_send_outgoing(self, pending, observation, cx);
        pending.transport.end_pretransport();
        self.reconcile_retirements();
        if let Some(kind) = self.session_fault() {
            lane_port::cancel_send_outgoing(
                &mut pending.transport,
                self.port_for_lane(lane_idx),
                self.context.sid,
            );
            return Poll::Ready(Err(SendError::SessionFault(kind)));
        }
        match transport_poll {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => Poll::Ready(Ok(())),
            Poll::Ready(Err(err)) => {
                if let SendError::Transport(transport_error) = err {
                    self.emit_transport_fault_event(lane_idx, lane_wire, transport_error);
                }
                Poll::Ready(Err(err))
            }
        }
    }

    #[inline(never)]
    pub(crate) fn finish_send_after_transport_runtime(
        &mut self,
        commit_plan: SendCommitPlan<'r>,
    ) -> SendCommitOutcome<'r> {
        let SendCommitPlan {
            proof:
                SendCommitProof {
                    transfer,
                    progress,
                    _borrow: _,
                },
        } = commit_plan;
        self.publish_send_progress_commit_plan(progress, transfer);
        SendCommitOutcome {
            _borrow: core::marker::PhantomData,
        }
    }

    #[inline(never)]
    fn emit_send_after_transport_event(&mut self, delta: &super::CommittedCommitDelta) {
        let event = crate::invariant_some(delta.event());
        let event_id = event.event_id(ids::ENDPOINT_SEND, ids::ENDPOINT_SESSION);
        self.emit_endpoint_event(event_id, event, 1);
    }

    #[inline(never)]
    pub(crate) fn poll_send_pending(
        &mut self,
        pending: &mut PendingSendIo<'r>,
        cx: &mut core::task::Context<'_>,
    ) -> Poll<SendResult<SendCommitPlan<'r>>> {
        match self.poll_send_transport(pending, cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => {
                let commit_plan = crate::invariant_some(pending.commit_plan.take());
                Poll::Ready(Ok(commit_plan))
            }
            Poll::Ready(Err(err)) => {
                pending.commit_plan = None;
                Poll::Ready(Err(err))
            }
        }
    }
}
