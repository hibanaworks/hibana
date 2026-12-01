//! Public endpoint polling entrypoints.

use core::task::Poll;

use super::{
    core::{
        OperationKernel, PublicActiveOp, PublicOpEdge, SendCommitOutcome, SendState,
        kernel_branch_recv, kernel_prepare_send, kernel_recv, kernel_send,
    },
    offer::OfferState,
};
use crate::{
    endpoint::{RecvError, RecvResult, SendError, SendResult, carrier::WaiterTransfer},
    transport::{
        Transport,
        wire::{CodecError, Payload},
    },
};

/// A callback may unwind while the resident send state is detached to poll it.
/// Preserve an unsubmitted input or a transport's prior Pending obligation.
struct DetachedSend<'a, 'op, 'r, T: Transport + 'r> {
    kernel: &'a mut OperationKernel<'op, 'r, T>,
    state: SendState<'r>,
}

impl<'r, T: Transport + 'r> Drop for DetachedSend<'_, '_, 'r, T> {
    fn drop(&mut self) {
        let restore = match &mut self.state {
            // Preparation still owns the original input. It has not crossed
            // the take that supplies the send-initialization or transport path.
            SendState::Preparing { input, .. } => input.is_some(),
            SendState::Sending { pending } => {
                if pending.transport.acceptance_may_be_unpublished() {
                    // An interrupted transport call may already have emitted the
                    // frame. Fail closed before this actor can retry the event.
                    // Wakers and transport cleanup belong to ordinary entry.
                    self.kernel.operation.public_active_op =
                        self.kernel.operation.public_active_op.fault();
                    self.kernel
                        .context
                        .session
                        .rendezvous()
                        .record_session_fault(
                            self.kernel.context.sid,
                            crate::rendezvous::SessionFaultKind::TransportClosed,
                        );
                }
                pending.transport.restore_after_unwind()
            }
            SendState::Done => false,
        };
        if restore {
            core::mem::swap(
                &mut self.kernel.operation.public_send_state,
                &mut self.state,
            );
        }
    }
}

impl<'r, T> OperationKernel<'_, 'r, T>
where
    T: Transport + 'r,
{
    #[inline]
    fn publish_public_route_branch(&mut self, label: u8) -> RecvResult<u8> {
        self.reconcile_retirements();
        match self.transition_public_op(PublicOpEdge::PublishRouteBranch) {
            super::core::PublicOpLease::Held => Ok(label),
            super::core::PublicOpLease::Rejected | super::core::PublicOpLease::Faulted => Err(
                RecvError::SessionFault(crate::invariant_some(self.session_fault())),
            ),
        }
    }

    #[inline]
    pub(in crate::endpoint) fn poll_public_offer(
        &mut self,
        cx: &mut core::task::Context<'_>,
        waiters: &mut WaiterTransfer,
    ) -> Poll<RecvResult<u8>> {
        if let Some(kind) = self.session_fault() {
            self.clear_endpoint_waiter(waiters);
            self.fail_session(kind);
            return Poll::Ready(Err(RecvError::SessionFault(kind)));
        }
        if self.operation.public_active_op != PublicActiveOp::Offer {
            self.public_op_busy_fault();
            let err = RecvError::PhaseInvariant;
            self.poison_for_recv_error(&err);
            return Poll::Ready(Err(err));
        }
        self.register_endpoint_waiter(waiters);
        if let Some(branch) = self.operation.public_route_branch.as_ref() {
            let label = branch.branch_meta.label;
            self.clear_endpoint_waiter(waiters);
            self.operation.public_offer_state = OfferState::new();
            return Poll::Ready(self.publish_public_route_branch(label));
        }
        let mut offer_state =
            core::mem::replace(&mut self.operation.public_offer_state, OfferState::new());
        let poll = self.poll_offer_state(&mut offer_state, cx);
        self.reconcile_retirements();
        let poll = match self.session_fault() {
            Some(kind) => Poll::Ready(Err(RecvError::SessionFault(kind))),
            None => poll,
        };
        match poll {
            Poll::Pending => {
                self.operation.public_offer_state = offer_state;
                Poll::Pending
            }
            Poll::Ready(Ok(label)) => {
                self.clear_endpoint_waiter(waiters);
                self.operation.public_offer_state = OfferState::new();
                if self.operation.public_route_branch.is_none() {
                    crate::invariant();
                }
                Poll::Ready(self.publish_public_route_branch(label))
            }
            Poll::Ready(Err(err)) => {
                offer_state.discard_terminal();
                self.clear_endpoint_waiter(waiters);
                let _ = self.transition_public_op(PublicOpEdge::FinishOffer);
                self.operation.public_offer_state = OfferState::new();
                self.poison_for_recv_error(&err);
                Poll::Ready(Err(err))
            }
        }
    }

    #[inline]
    pub(in crate::endpoint) fn poll_public_recv(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        validate: for<'a> fn(Payload<'a>) -> Result<(), CodecError>,
        cx: &mut core::task::Context<'_>,
        waiters: &mut WaiterTransfer,
    ) -> Poll<RecvResult<crate::endpoint::transfer::RecvOutput<'r>>> {
        if self.operation.public_active_op == PublicActiveOp::BranchRecv {
            return self.poll_public_branch_recv(
                logical_label,
                payload_kind,
                validate,
                cx,
                waiters,
            );
        }
        if let Some(kind) = self.session_fault() {
            self.clear_endpoint_waiter(waiters);
            self.fail_session(kind);
            return Poll::Ready(Err(RecvError::SessionFault(kind)));
        }
        if self.operation.public_active_op != PublicActiveOp::Recv {
            self.public_op_busy_fault();
            let err = RecvError::PhaseInvariant;
            self.poison_for_recv_error(&err);
            return Poll::Ready(Err(err));
        }
        self.register_endpoint_waiter(waiters);
        let mut recv_state = core::mem::replace(
            &mut self.operation.public_recv_state,
            super::recv::RecvState::new(),
        );
        match kernel_recv(
            self,
            logical_label,
            payload_kind,
            validate,
            &mut recv_state,
            cx,
        ) {
            Poll::Pending => {
                self.operation.public_recv_state = recv_state;
                Poll::Pending
            }
            Poll::Ready(result) => {
                self.clear_endpoint_waiter(waiters);
                let _ = self.transition_public_op(PublicOpEdge::FinishRecv);
                self.operation.public_recv_state = super::recv::RecvState::new();
                match result {
                    Ok(payload) => Poll::Ready(Ok(payload)),
                    Err(RecvError::Unavailable) => Poll::Ready(Err(RecvError::Unavailable)),
                    Err(err) => {
                        self.poison_for_recv_error(&err);
                        Poll::Ready(Err(err))
                    }
                }
            }
        }
    }

    #[inline]
    pub(in crate::endpoint) fn poll_public_branch_recv(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        validate: for<'a> fn(Payload<'a>) -> Result<(), crate::transport::wire::CodecError>,
        cx: &mut core::task::Context<'_>,
        waiters: &mut WaiterTransfer,
    ) -> Poll<RecvResult<crate::endpoint::transfer::RecvOutput<'r>>> {
        if let Some(kind) = self.session_fault() {
            self.clear_endpoint_waiter(waiters);
            self.fail_session(kind);
            return Poll::Ready(Err(RecvError::SessionFault(kind)));
        }
        if self.operation.public_active_op != PublicActiveOp::BranchRecv {
            self.public_op_busy_fault();
            let err = RecvError::PhaseInvariant;
            self.poison_for_recv_error(&err);
            return Poll::Ready(Err(err));
        }
        self.register_endpoint_waiter(waiters);
        let mut branch_recv_state = core::mem::replace(
            &mut self.operation.public_branch_recv_state,
            super::branch_recv::BranchRecvState::empty(),
        );
        if self.operation.public_route_branch.is_none() {
            self.clear_endpoint_waiter(waiters);
            self.operation.public_branch_recv_state = super::branch_recv::BranchRecvState::empty();
            self.public_op_busy_fault();
            let err = RecvError::PhaseInvariant;
            return Poll::Ready(Err(err));
        }
        match kernel_branch_recv(
            self,
            logical_label,
            payload_kind,
            validate,
            &mut branch_recv_state,
            cx,
        ) {
            Poll::Pending => {
                self.operation.public_branch_recv_state = branch_recv_state;
                Poll::Pending
            }
            Poll::Ready(result) => match result {
                Ok(payload) => {
                    self.clear_endpoint_waiter(waiters);
                    let _ = self.transition_public_op(PublicOpEdge::FinishBranchRecv);
                    self.operation.public_branch_recv_state =
                        super::branch_recv::BranchRecvState::empty();
                    let branch = crate::invariant_some(self.operation.public_route_branch.take());
                    if branch.offered_frame.is_some() {
                        crate::invariant();
                    }
                    Poll::Ready(Ok(payload))
                }
                Err(err) => {
                    if let Some(branch) = self.operation.public_route_branch.take() {
                        branch.discard_terminal();
                    }
                    self.clear_endpoint_waiter(waiters);
                    let _ = self.transition_public_op(PublicOpEdge::FinishBranchRecv);
                    self.operation.public_branch_recv_state =
                        super::branch_recv::BranchRecvState::empty();
                    self.poison_for_recv_error(&err);
                    Poll::Ready(Err(err))
                }
            },
        }
    }

    fn begin_public_send_poll(&mut self, waiters: &mut WaiterTransfer) -> SendResult<bool> {
        let active_op = self.operation.public_active_op;
        let branch_send = active_op == PublicActiveOp::BranchSend;
        if let Some(kind) = self.session_fault() {
            self.clear_endpoint_waiter(waiters);
            self.fail_session(kind);
            return Err(SendError::SessionFault(kind));
        }
        if active_op != PublicActiveOp::Send && active_op != PublicActiveOp::BranchSend {
            self.public_op_busy_fault();
            let err = SendError::PhaseInvariant;
            self.poison_for_send_error(&err);
            return Err(err);
        }
        self.register_endpoint_waiter(waiters);
        Ok(branch_send)
    }

    fn finish_public_send<R>(
        &mut self,
        branch_send: bool,
        result: SendResult<R>,
        waiters: &mut WaiterTransfer,
    ) -> SendResult<R> {
        self.clear_endpoint_waiter(waiters);
        let edge = if branch_send {
            PublicOpEdge::FinishBranchSend
        } else {
            PublicOpEdge::FinishSend
        };
        let _ = self.transition_public_op(edge);
        self.operation.public_send_state = SendState::Done;
        match result {
            Ok(outcome) => {
                if branch_send {
                    let branch = crate::invariant_some(self.operation.public_route_branch.take());
                    if branch.offered_frame.is_some() {
                        crate::invariant();
                    }
                }
                Ok(outcome)
            }
            Err(SendError::Unavailable) if !branch_send => Err(SendError::Unavailable),
            Err(err) => {
                if branch_send && let Some(branch) = self.operation.public_route_branch.take() {
                    branch.discard_terminal();
                }
                self.poison_for_send_error(&err);
                Err(err)
            }
        }
    }

    fn with_detached_send<R>(
        &mut self,
        f: impl FnOnce(&mut Self, &mut SendState<'r>) -> R,
    ) -> (R, SendState<'r>) {
        let state = core::mem::replace(&mut self.operation.public_send_state, SendState::Done);
        let mut detached = DetachedSend {
            kernel: self,
            state,
        };
        let result = f(detached.kernel, &mut detached.state);
        (
            result,
            core::mem::replace(&mut detached.state, SendState::Done),
        )
    }

    /// Retain the same prepared send and input as ordinary polling, without
    /// invoking the transport or publishing a send commit.
    pub(in crate::endpoint) fn poll_public_send_admission(
        &mut self,
        waiters: &mut WaiterTransfer,
    ) -> Poll<SendResult<()>> {
        let branch_send = self.begin_public_send_poll(waiters)?;
        let (poll, state) =
            self.with_detached_send(|kernel, state| kernel_prepare_send(kernel, state, &mut None));
        self.operation.public_send_state = state;
        match poll {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => {
                self.clear_endpoint_waiter(waiters);
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => {
                Poll::Ready(self.finish_public_send(branch_send, Err(error), waiters))
            }
        }
    }

    #[inline]
    pub(in crate::endpoint) fn poll_public_send(
        &mut self,
        cx: &mut core::task::Context<'_>,
        waiters: &mut WaiterTransfer,
    ) -> Poll<SendResult<SendCommitOutcome<'r>>> {
        let branch_send = self.begin_public_send_poll(waiters)?;
        let (poll, send_state) =
            self.with_detached_send(|kernel, state| kernel_send(kernel, state, &mut None, cx));
        match poll {
            Poll::Pending => {
                self.operation.public_send_state = send_state;
                Poll::Pending
            }
            Poll::Ready(result) => {
                Poll::Ready(self.finish_public_send(branch_send, result, waiters))
            }
        }
    }
}
