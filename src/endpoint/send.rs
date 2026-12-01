//! Send future.
//!
//! [`crate::Endpoint::send`] creates an affine future without publishing runtime
//! progress. The projected send descriptor is previewed on first poll, and only
//! an armed resident send is restored on drop.

use core::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use crate::{
    endpoint::{
        EndpointError, EndpointOp, SendError, SendResult,
        carrier::{SendAcquisition, WaiterTransfer},
        kernel,
    },
    transport::wire::WireEncode,
};

pub(crate) mod seal {
    pub trait Sealed {}
}

/// A send's protocol preparation and transport completion share one future.
/// Ordinary application code awaits it directly. I/O integrations may inspect
/// readiness before polling transport, without inferring it from a cancelled
/// transport operation or a different `offer()` candidate.
pub trait SendRequest: Future<Output = Result<(), EndpointError>> + seal::Sealed {
    /// Prepare this exact typed send, without polling `Transport::poll_send`
    /// or committing communication. Before the first ordinary `Future::poll`,
    /// `Pending` means this future has not sent through the transport.
    /// `Ready(Ok(()))` retains the prepared operation;
    /// await this same future to send it. It does not mean peer receipt.
    ///
    /// After any error, do not poll this future again. Dropping an owned send
    /// still faults the run and never restores the moved Endpoint, including
    /// when preparation was pending. An ordinary borrowed send can be dropped
    /// before transport without issuing a frame or advancing source progress.
    /// Calling this after transport polling never retracts prior I/O.
    fn poll_admission(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output>;
}

#[derive(Clone, Copy)]
enum SendFutureState {
    DirectUnarmed {
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
    },
    Armed,
    ReadyError(SendError),
    Done,
}

struct RawSendFuture<'a, 'e, 'r, const ROLE: u8> {
    endpoint: Option<super::target::OperationTarget<'e, 'r, ROLE>>,
    payload: Option<kernel::RawSendPayload>,
    state: SendFutureState,
    _payload_borrow: core::marker::PhantomData<&'a ()>,
}

pub(crate) struct SendFuture<'a, 'e, 'r, const ROLE: u8> {
    raw: RawSendFuture<'a, 'e, 'r, ROLE>,
}

impl<'a, 'e, 'r, const ROLE: u8> SendFuture<'a, 'e, 'r, ROLE> {
    #[inline]
    pub(crate) fn pending_direct(
        endpoint: super::target::OperationTarget<'e, 'r, ROLE>,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        payload: &'a impl WireEncode,
    ) -> Self {
        Self {
            raw: RawSendFuture::pending(
                endpoint,
                SendFutureState::DirectUnarmed {
                    logical_label,
                    payload_kind,
                },
                Some(kernel::RawSendPayload::from_typed(payload)),
            ),
        }
    }

    #[inline]
    pub(crate) fn pending_branch(
        endpoint: super::target::OperationTarget<'e, 'r, ROLE>,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        payload: &'a impl WireEncode,
    ) -> Self {
        // The carrier's initialization guard owns the inherited preview until
        // this eager conversion returns. No RawSendFuture Drop may release it
        // while a notification is unwinding through the constructor.
        let mut raw = RawSendFuture::pending(
            endpoint,
            SendFutureState::DirectUnarmed {
                logical_label,
                payload_kind,
            },
            Some(kernel::RawSendPayload::from_typed(payload)),
        );
        match raw.acquire(logical_label, payload_kind, true) {
            Ok(()) => raw.state = SendFutureState::Armed,
            Err(error) => {
                raw.state = SendFutureState::ReadyError(error);
                raw.endpoint = None;
            }
        }
        Self { raw }
    }
}

impl<'a, 'e, 'r, const ROLE: u8> RawSendFuture<'a, 'e, 'r, ROLE> {
    #[inline]
    fn pending(
        endpoint: super::target::OperationTarget<'e, 'r, ROLE>,
        state: SendFutureState,
        payload: Option<kernel::RawSendPayload>,
    ) -> Self {
        Self {
            endpoint: Some(endpoint),
            payload,
            state,
            _payload_borrow: core::marker::PhantomData,
        }
    }

    #[inline]
    fn mark_done(&mut self) {
        self.endpoint = None;
        self.state = SendFutureState::Done;
    }

    #[inline]
    fn arm_on_first_poll(&mut self) -> SendResult<()> {
        let (logical_label, payload_kind) = match self.state {
            SendFutureState::Armed => return Ok(()),
            SendFutureState::DirectUnarmed {
                logical_label,
                payload_kind,
            } => (logical_label, payload_kind),
            SendFutureState::ReadyError(_) | SendFutureState::Done => crate::invariant(),
        };
        let result = self.acquire(logical_label, payload_kind, false);
        if result.is_err() {
            self.mark_done();
        }
        result
    }

    fn acquire(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        eager_branch: bool,
    ) -> SendResult<()> {
        let payload = crate::invariant_some(self.payload);
        let endpoint = crate::invariant_some(self.endpoint.as_mut());
        endpoint.begin_public_send_state(
            logical_label,
            payload_kind,
            SendAcquisition {
                input: kernel::lane_port::SendInput::Payload(payload),
                acquired: &mut || {
                    self.payload = None;
                    if !eager_branch {
                        self.state = SendFutureState::Armed;
                    }
                },
                eager_branch,
            },
        )
    }

    #[inline]
    fn poll_raw(&mut self, cx: &mut Context<'_>) -> Poll<SendResult<()>> {
        if self
            .endpoint
            .as_ref()
            .is_some_and(|target| target.is_interrupted())
        {
            return Poll::Ready(Err(SendError::Interrupted));
        }
        if let SendFutureState::ReadyError(error) = self.state {
            self.mark_done();
            return Poll::Ready(Err(error));
        }
        // Cloning a caller-owned waker may unwind. Keep the unsubmitted input
        // and this future's current lease state intact until cloning succeeds.
        let waiters = WaiterTransfer::with_replacement(cx.waker());
        if let Err(error) = self.arm_on_first_poll() {
            return Poll::Ready(Err(error));
        }
        let poll = {
            let endpoint = crate::invariant_some(self.endpoint.as_mut());
            endpoint.poll_send(cx, waiters)
        };
        match poll {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(_outcome)) => {
                self.mark_done();
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(err)) => {
                self.mark_done();
                Poll::Ready(Err(err))
            }
        }
    }
}

impl<'a, 'e, 'r, const ROLE: u8> Future for SendFuture<'a, 'e, 'r, ROLE> {
    type Output = core::result::Result<(), EndpointError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = /* SAFETY: SendFuture has no self-referential fields; its raw endpoint future owns the resident operation state separately. */ unsafe { self.get_unchecked_mut() };
        match this.raw.poll_raw(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Ok(())) => Poll::Ready(Ok(())),
            Poll::Ready(Err(err)) => Poll::Ready(Err(EndpointError::new(EndpointOp::Send, err))),
        }
    }
}

impl<const ROLE: u8> seal::Sealed for SendFuture<'_, '_, '_, ROLE> {}

impl<const ROLE: u8> SendRequest for SendFuture<'_, '_, '_, ROLE> {
    fn poll_admission(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let raw = &mut this.raw;
        if raw
            .endpoint
            .as_ref()
            .is_some_and(|target| target.is_interrupted())
        {
            return Poll::Ready(Err(EndpointError::new(
                EndpointOp::Send,
                SendError::Interrupted,
            )));
        }
        if let SendFutureState::ReadyError(error) = raw.state {
            raw.mark_done();
            return Poll::Ready(Err(EndpointError::new(EndpointOp::Send, error)));
        }
        let waiters = WaiterTransfer::with_replacement(cx.waker());
        if let Err(error) = raw.arm_on_first_poll() {
            return Poll::Ready(Err(EndpointError::new(EndpointOp::Send, error)));
        }
        let poll = crate::invariant_some(raw.endpoint.as_mut()).poll_send_admission(waiters);
        if matches!(poll, Poll::Ready(Err(_))) {
            raw.mark_done();
        }
        poll.map_err(|error| EndpointError::new(EndpointOp::Send, error))
    }
}

impl<'a, 'e, 'r, const ROLE: u8> Drop for RawSendFuture<'a, 'e, 'r, ROLE> {
    fn drop(&mut self) {
        if let Some(endpoint) = self.endpoint.as_mut()
            && let SendFutureState::Armed = self.state
        {
            /* SAFETY: an armed send future holds the public send lease.
            Drop owns the future and releases that lease exactly once
            through the same endpoint pointer. */
            endpoint.release_public_operation();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SendFuture;
    use core::mem::size_of;

    type SendFut = SendFuture<'static, 'static, 'static, 0>;
    type SendFutAltRole = SendFuture<'static, 'static, 'static, 1>;

    #[test]
    fn send_future_stays_within_size_budget() {
        const WORD: usize = size_of::<usize>();
        assert!(
            size_of::<SendFut>() <= 6 * WORD,
            "SendFuture includes one word distinguishing owned and scoped operation targets"
        );
    }

    #[test]
    fn send_future_layout_is_message_independent() {
        assert_eq!(size_of::<SendFut>(), size_of::<SendFutAltRole>());
    }
}
