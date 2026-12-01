use super::{
    core::{OperationKernel, PreparedCommitDelta, PreparedViewCommit},
    lane_port,
    offer::BranchMeta,
};
use crate::{
    endpoint::{RecvError, RecvResult},
    observe::ids,
    rendezvous::SessionFaultKind,
    transport::{
        Transport,
        wire::{CodecError, Payload},
    },
};

pub(super) enum RecvCommitPayload<'r> {
    Wire(lane_port::ReceivedFrame<'r>),
    NonWire(Payload<'r>),
}

pub(super) struct RecvCommitPlan<'r> {
    kind: RecvCommitPlanKind,
    delta: PreparedCommitDelta,
    payload: RecvCommitPayload<'r>,
}

/// Owns the unresolved frame across validation, retirement callbacks and
/// preflight. A terminal disposition disarms the unwind cleanup.
struct RecvValidation<'a, 'op, 'r, T: Transport + 'r> {
    kernel: &'a mut OperationKernel<'op, 'r, T>,
    payload: Option<RecvCommitPayload<'r>>,
}

impl<'r, T: Transport> RecvValidation<'_, '_, 'r, T> {
    fn discard(mut self) {
        crate::invariant_some(self.payload.take()).discard_uncommitted();
    }

    fn into_payload(mut self) -> Payload<'r> {
        crate::invariant_some(self.payload.take()).into_payload()
    }
}

impl<T: Transport> Drop for RecvValidation<'_, '_, '_, T> {
    fn drop(&mut self) {
        if let Some(payload) = self.payload.take() {
            payload.discard_uncommitted();
            let kernel = &mut self.kernel;
            kernel.operation.public_active_op = kernel.operation.public_active_op.fault();
            kernel
                .context
                .session
                .rendezvous()
                .record_session_fault(kernel.context.sid, SessionFaultKind::DecodeFailed);
        }
    }
}

enum RecvCommitPlanKind {
    Direct,
    Branch { branch: BranchMeta },
}

impl<'r> RecvCommitPayload<'r> {
    #[inline]
    pub(super) const fn wire(frame: lane_port::ReceivedFrame<'r>) -> Self {
        Self::Wire(frame)
    }

    #[inline]
    pub(super) const fn non_wire(payload: Payload<'r>) -> Self {
        Self::NonWire(payload)
    }

    fn validate<F, E>(&self, validate: F) -> Result<(), E>
    where
        F: FnOnce(Payload<'r>) -> Result<(), E>,
    {
        match self {
            Self::Wire(frame) => frame.validated_payload(validate).map(|_| ()),
            Self::NonWire(payload) => validate(*payload),
        }
    }

    fn discard_uncommitted(self) {
        match self {
            Self::Wire(frame) => frame.discard_uncommitted(),
            Self::NonWire(_) => {}
        }
    }

    fn into_payload(self) -> Payload<'r> {
        match self {
            Self::Wire(frame) => frame.into_payload(),
            Self::NonWire(payload) => payload,
        }
    }
}

impl<'r> RecvCommitPlan<'r> {
    #[inline]
    pub(super) const fn direct(
        delta: PreparedCommitDelta,
        frame: lane_port::ReceivedFrame<'r>,
    ) -> Self {
        Self {
            kind: RecvCommitPlanKind::Direct,
            delta,
            payload: RecvCommitPayload::Wire(frame),
        }
    }

    #[inline]
    pub(super) const fn branch(
        branch: BranchMeta,
        delta: PreparedCommitDelta,
        payload: RecvCommitPayload<'r>,
    ) -> Self {
        Self {
            kind: RecvCommitPlanKind::Branch { branch },
            delta,
            payload,
        }
    }
}

impl<'r, T> OperationKernel<'_, 'r, T>
where
    T: Transport + 'r,
{
    pub(super) fn publish_recv_commit_plan<F>(
        &mut self,
        plan: RecvCommitPlan<'r>,
        validate: F,
    ) -> RecvResult<crate::endpoint::transfer::RecvOutput<'r>>
    where
        F: FnOnce(Payload<'r>) -> Result<(), CodecError>,
    {
        let RecvCommitPlan {
            kind,
            delta,
            payload,
        } = plan;
        let mut issue = None;
        let guard = RecvValidation {
            kernel: self,
            payload: Some(payload),
        };
        let validation = crate::invariant_some(guard.payload.as_ref()).validate(|payload| {
            if let Some(event) = delta.event() {
                issue = guard
                    .kernel
                    .prepare_received_view(event.eff_index(), payload)?;
            }
            if issue.is_some() {
                Ok(())
            } else {
                validate(payload).map_err(RecvError::Codec)
            }
        });
        let retired = guard.kernel.reconcile_retirements();
        if let Some(kind) = guard.kernel.session_fault() {
            guard.discard();
            return Err(RecvError::SessionFault(kind));
        }
        if let Err(err) = validation {
            guard.discard();
            return Err(err);
        }

        // A successful wire validator can drop a completed sibling without
        // faulting the session. A fresh visit still needs its entry resources.
        if retired
            && !guard
                .kernel
                .preflight_roll_entry_views(delta.event())
                .is_ok_and(|scope| {
                    delta
                        .body_reentry()
                        .same(scope.unwrap_or_else(crate::global::const_dsl::ScopeId::none))
                })
        {
            guard.discard();
            return Err(RecvError::PhaseInvariant);
        }

        let payload = guard.into_payload();
        let (committed, owner) =
            self.commit_prepared_delta(delta, issue.map(PreparedViewCommit::Issue));
        let output = match owner {
            Some(owner) => crate::endpoint::transfer::RecvOutput::Endpoint(owner),
            None => crate::endpoint::transfer::RecvOutput::Payload(payload),
        };
        if let RecvCommitPlanKind::Branch { branch } = kind {
            self.publish_branch_preview_commit_plan(branch, &committed);
        }
        if let Some(event) = committed.event() {
            let id = event.event_id(ids::ENDPOINT_RECV, ids::ENDPOINT_SESSION);
            self.emit_endpoint_event(id, event, 2);
        }
        Ok(output)
    }
}
