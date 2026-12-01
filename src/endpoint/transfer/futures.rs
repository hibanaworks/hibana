use crate::endpoint::{
    Endpoint, EndpointError, EndpointOp, RouteBranch,
    carrier::{RawRecvOutput, SendAcquisition, WaiterTransfer},
    futures::RawRecvFuture,
    kernel::lane_port::SendInput,
};
use crate::{
    eff::EventPayload,
    transport::wire::{CodecError, Payload},
};
use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

enum OwnedSendPhase {
    Direct(u8),
    Branch(u8),
    Pending,
    Done,
}

pub(super) struct OwnedSendFuture<'e, 'r, const ROLE: u8, const RESOURCE: u8> {
    endpoint: super::super::target::OperationTarget<'e, 'r, ROLE>,
    payload: Endpoint<'r, RESOURCE>,
    phase: OwnedSendPhase,
}

impl<'e, 'r, const ROLE: u8, const RESOURCE: u8> OwnedSendFuture<'e, 'r, ROLE, RESOURCE> {
    fn arm(&mut self) -> crate::endpoint::SendResult<()> {
        let (label, inherited_preview) = match self.phase {
            OwnedSendPhase::Direct(label) => (label, false),
            OwnedSendPhase::Branch(label) => (label, true),
            OwnedSendPhase::Pending => return Ok(()),
            OwnedSendPhase::Done => crate::invariant(),
        };
        let transfer = super::EndpointTransfer::borrowed(&self.payload.owner);
        let result = self.endpoint.begin_public_send_state(
            label,
            EventPayload::Endpoint(RESOURCE),
            SendAcquisition {
                input: SendInput::Endpoint(transfer),
                acquired: &mut || self.phase = OwnedSendPhase::Pending,
                eager_branch: false,
            },
        );
        if result.is_err() {
            self.phase = OwnedSendPhase::Done;
            if inherited_preview {
                self.endpoint.release_public_operation();
            }
        }
        result
    }

    pub(super) fn direct(
        endpoint: super::super::target::OperationTarget<'e, 'r, ROLE>,
        label: u8,
        payload: Endpoint<'r, RESOURCE>,
    ) -> Self {
        let future = Self {
            endpoint,
            payload,
            phase: OwnedSendPhase::Direct(label),
        };
        #[cfg(all(test, hibana_repo_tests))]
        crate::endpoint::proof_snapshot::owned_future::record_seal(
            &future.endpoint,
            &future.payload.owner,
            label,
        );
        future
    }
    pub(super) fn branch(
        branch: RouteBranch<'e, 'r, ROLE>,
        label: u8,
        payload: Endpoint<'r, RESOURCE>,
    ) -> Self {
        let branch = core::mem::ManuallyDrop::new(branch);
        let future = Self {
            // SAFETY: the consumed branch transfers its unique borrow.
            endpoint: unsafe { core::ptr::read(&branch.target) }.with_metadata(()),
            payload,
            phase: OwnedSendPhase::Branch(label),
        };
        #[cfg(all(test, hibana_repo_tests))]
        crate::endpoint::proof_snapshot::owned_future::record_seal(
            &future.endpoint,
            &future.payload.owner,
            label,
        );
        future
    }
}

impl<'e, 'r, const ROLE: u8, const RESOURCE: u8> Future
    for OwnedSendFuture<'e, 'r, ROLE, RESOURCE>
{
    type Output = Result<(), EndpointError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.endpoint.is_interrupted() {
            return Poll::Ready(Err(EndpointError::new(
                EndpointOp::Send,
                crate::endpoint::SendError::Interrupted,
            )));
        }
        let waiters = WaiterTransfer::with_replacement(cx.waker());
        if let Err(error) = this.arm() {
            let result = Poll::Ready(Err(EndpointError::new(EndpointOp::Send, error)));
            #[cfg(all(test, hibana_repo_tests))]
            crate::endpoint::proof_snapshot::owned_future::record_poll(&this.payload.owner, result);
            return result;
        }
        let result = match this.endpoint.poll_send(cx, waiters) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                this.phase = OwnedSendPhase::Done;
                Poll::Ready(
                    result
                        .map(|_| ())
                        .map_err(|error| EndpointError::new(EndpointOp::Send, error)),
                )
            }
        };
        #[cfg(all(test, hibana_repo_tests))]
        crate::endpoint::proof_snapshot::owned_future::record_poll(&this.payload.owner, result);
        result
    }
}

impl<const ROLE: u8, const RESOURCE: u8> crate::endpoint::send::seal::Sealed
    for OwnedSendFuture<'_, '_, ROLE, RESOURCE>
{
}

impl<const ROLE: u8, const RESOURCE: u8> crate::SendRequest
    for OwnedSendFuture<'_, '_, ROLE, RESOURCE>
{
    fn poll_admission(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if this.endpoint.is_interrupted() {
            return Poll::Ready(Err(EndpointError::new(
                EndpointOp::Send,
                crate::endpoint::SendError::Interrupted,
            )));
        }
        let waiters = WaiterTransfer::with_replacement(cx.waker());
        this.arm()
            .map_err(|error| EndpointError::new(EndpointOp::Send, error))?;
        let poll = this.endpoint.poll_send_admission(waiters);
        if matches!(poll, Poll::Ready(Err(_))) {
            this.phase = OwnedSendPhase::Done;
        }
        poll.map_err(|error| EndpointError::new(EndpointOp::Send, error))
    }
}

impl<const ROLE: u8, const RESOURCE: u8> Drop for OwnedSendFuture<'_, '_, ROLE, RESOURCE> {
    fn drop(&mut self) {
        #[cfg(all(test, hibana_repo_tests))]
        crate::endpoint::proof_snapshot::owned_future::record_drop(&self.payload.owner);
        // The payload owner is dropped after cancellation. A committed transfer
        // has invalidated its tag; an aborted transfer cancels the current run.
        match self.phase {
            OwnedSendPhase::Pending | OwnedSendPhase::Branch(_) => {
                self.endpoint.release_public_operation();
            }
            OwnedSendPhase::Direct(_) | OwnedSendPhase::Done => {}
        }
    }
}

pub(super) struct OwnedRecvFuture<'e, 'r, const ROLE: u8, const RESOURCE: u8> {
    raw: RawRecvFuture<'e, 'r, ROLE>,
    label: u8,
}

fn validate_envelope<const RESOURCE: u8>(payload: Payload<'_>) -> Result<(), CodecError> {
    let bytes = payload.as_bytes();
    if bytes.len() == 3 && bytes[0] == RESOURCE {
        Ok(())
    } else {
        Err(CodecError::Malformed)
    }
}

impl<'e, 'r, const ROLE: u8, const RESOURCE: u8> OwnedRecvFuture<'e, 'r, ROLE, RESOURCE> {
    pub(super) fn direct(
        endpoint: super::super::target::OperationTarget<'e, 'r, ROLE>,
        label: u8,
    ) -> Self {
        Self {
            raw: RawRecvFuture::new(endpoint, label, EventPayload::Endpoint(RESOURCE)),
            label,
        }
    }
    pub(super) fn branch(branch: RouteBranch<'e, 'r, ROLE>, label: u8) -> Self {
        Self {
            raw: RawRecvFuture::from_branch(branch),
            label,
        }
    }
}

impl<'e, 'r, const ROLE: u8, const RESOURCE: u8> Future
    for OwnedRecvFuture<'e, 'r, ROLE, RESOURCE>
{
    type Output = Result<Endpoint<'r, RESOURCE>, EndpointError>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let kind = EventPayload::Endpoint(RESOURCE);
        let result = this
            .raw
            .poll_raw(this.label, kind, validate_envelope::<RESOURCE>, cx);
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(error)) => {
                Poll::Ready(Err(EndpointError::new(EndpointOp::Recv, error)))
            }
            Poll::Ready(Ok(RawRecvOutput::Endpoint(owner))) => {
                // SAFETY: the receive commit issued this unique view in the
                // same pinned runtime as the carrier borrowed for 'r. Its
                // lifetime is independent of the temporary frame borrow 'e.
                match unsafe { owner.into_endpoint::<RESOURCE>() } {
                    Ok(endpoint) => Poll::Ready(Ok(endpoint)),
                    Err(_) => crate::invariant(),
                }
            }
            Poll::Ready(Ok(RawRecvOutput::Payload(_))) => crate::invariant(),
        }
    }
}
