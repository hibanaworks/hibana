// # Unsafe Owner Contract
//
// This fragment owns only the public endpoint facade's carrier dispatch
// boundary. Each unsafe call dereferences the rendezvous-installed endpoint
// carrier header and forwards the issued role/generation tag to the kernel owner. The
// endpoint borrow keeps role-local aliasing exclusive; this fragment must not
// cache raw kernel pointers or publish progress without the carrier operation.

use super::{
    Endpoint, EndpointError, RecvResult, RouteBranch, SendResult, carrier, futures::OfferFuture,
    kernel,
};
use crate::transport::wire::{CodecError, Payload};
use core::task::{Context, Poll};

impl<'r, const ROLE: u8> Endpoint<'r, ROLE> {
    #[inline]
    fn new(
        ptr: core::ptr::NonNull<carrier::KernelEndpointHeader>,
        handle: carrier::EndpointHandle,
    ) -> Self {
        // SAFETY: the rendezvous attachment retains this issued actor for 'r.
        match unsafe { super::owner::EndpointOwner::new(ptr, handle).into_endpoint() } {
            Ok(endpoint) => endpoint,
            Err(_owner) => crate::invariant(),
        }
    }

    #[inline]
    pub(crate) fn from_handle(
        ptr: core::ptr::NonNull<carrier::KernelEndpointHeader>,
        handle: carrier::EndpointHandle,
    ) -> Self {
        Self::new(ptr, handle)
    }

    #[inline]
    /// Send the next message permitted by the local protocol.
    ///
    /// Ordinary payloads are borrowed. An [`Endpoint`] payload moves into the send
    /// future when it is created, so the sender can no longer use that value.
    /// Cancelling or failing the send does not return the transferred right.
    /// Dropping an unfinished owned-send future faults the local session run,
    /// including when a deadline cancels it before its first poll.
    /// An unfinished predecessor on this view or payload returns `OutOfOrder`.
    ///
    /// Success means the transport accepted the frame, not that the peer has
    /// received it. Dropping a pending send invokes the transport's cancellation
    /// contract. A protocol mismatch faults the local session run.
    pub fn send<'a, 'e, M>(
        &'e mut self,
        payload: <M::Payload as crate::global::PayloadSpec>::SendArgument<'a, 'r>,
    ) -> impl super::SendRequest + 'a + use<'a, 'e, 'r, M, ROLE>
    where
        M: crate::g::Message + 'a,
        M::Payload: 'a,
        'e: 'a,
        'r: 'e,
    {
        <M::Payload as crate::global::PayloadSpec>::send::<M, ROLE>(
            super::target::OperationTarget::new(self),
            payload,
        )
    }

    #[inline]
    /// Receive the next message permitted by the local protocol.
    ///
    /// The message label and payload format must match `M`. Fixed-size payloads
    /// reject trailing bytes. Decoded data may borrow the receive buffer until
    /// this endpoint borrow ends.
    ///
    /// An [`Endpoint`] payload returns the transferred role's continuation, tied to
    /// the receiving runtime rather than the temporary frame borrow. The caller
    /// can retain it while using this endpoint for other protocol operations.
    /// A rejected frame or transport error faults the local session run.
    pub fn recv<'e, M>(
        &'e mut self,
    ) -> impl core::future::Future<
        Output = Result<
            <M::Payload as crate::global::PayloadSpec>::Received<'e, 'r>,
            EndpointError,
        >,
    > + 'e
    where
        M: crate::g::Message + 'e,
        'r: 'e,
    {
        <M::Payload as crate::global::PayloadSpec>::recv::<M, ROLE>(
            super::target::OperationTarget::new(self),
        )
    }

    #[inline]
    /// Preview a protocol choice or incoming operation without advancing it.
    ///
    /// Returns a [`RouteBranch`] whose
    /// [`RouteBranch::label`] identifies the previewed operation. After a branch
    /// is selected, later calls can preview its next send or incoming receive.
    /// Dropping the future before completion leaves endpoint progress unchanged.
    /// An enabled ordinary input can also be previewed, including a roll's
    /// next visit or its continuation. Such an input makes no route decision.
    /// Use [`Endpoint::recv`] when the expected message is known.
    /// Choices resolved by the application require a registered resolver.
    ///
    /// When independent choices are ready together, their preview order is
    /// unspecified. Use `g::seq` for a required order. Borrow `g::par` fragments
    /// with [`Endpoint::par`] and poll them concurrently to keep them independent.
    pub fn offer<'e>(
        &'e mut self,
    ) -> impl core::future::Future<
        Output = core::result::Result<RouteBranch<'e, 'r, ROLE>, EndpointError>,
    > + 'e {
        OfferFuture::new(super::target::OperationTarget::new(self))
    }
}

impl<'e, 'r, const ROLE: u8, D> super::target::OperationTarget<'e, 'r, ROLE, D> {
    #[inline]
    fn ops(&self) -> &carrier::EndpointOps {
        /* SAFETY: `Endpoint::from_handle` stores a non-null `KernelEndpointHeader`
        pointer installed by the rendezvous carrier; the header remains pinned for
        `'r`, and this shared read exposes only the immutable ops table. */
        unsafe { self.parts().0.as_ref().ops() }
    }

    #[inline]
    fn erased_ptr(&self) -> core::ptr::NonNull<()> {
        self.parts().0.cast()
    }

    #[inline]
    pub(super) fn release_public_operation(&mut self) {
        unsafe {
            /* SAFETY: this target retains its exclusive whole-view or arm
            borrow. The carrier validates the issued generation and the
            compiled region, and serializes synchronous kernel entries. */
            (self.ops().release_operation)(self.erased_ptr(), self.parts().1);
        }
    }

    #[inline]
    #[must_use]
    fn call_lease_op(
        &mut self,
        op: unsafe fn(core::ptr::NonNull<()>, carrier::OperationHandle) -> kernel::PublicOpLease,
    ) -> kernel::PublicOpLease {
        unsafe {
            /* SAFETY: this target retains its exclusive whole-view or arm
            borrow. The carrier validates the issued generation and compiled
            region before installing this operation's resident state. */
            op(self.erased_ptr(), self.parts().1)
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn init_public_offer_state(&mut self) -> kernel::PublicOpLease {
        self.call_lease_op(self.ops().init_public_offer_state)
    }

    #[inline]
    pub(super) fn begin_public_send_state(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        acquisition: carrier::SendAcquisition<'_>,
    ) -> SendResult<()> {
        // SAFETY: the issued handle and pinned carrier belong to this uniquely
        // borrowed Endpoint. The callback only records acquisition and never calls user code.
        unsafe {
            (self.ops().init_public_send_state)(
                self.erased_ptr(),
                self.parts().1,
                logical_label,
                payload_kind,
                acquisition,
            )
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn init_public_recv_state(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
    ) -> kernel::PublicOpLease {
        // SAFETY: this target owns the operation borrow for its live view.
        unsafe {
            (self.ops().init_public_recv_state)(
                self.erased_ptr(),
                self.parts().1,
                logical_label,
                payload_kind,
            )
        }
    }

    #[inline]
    #[must_use]
    pub(super) fn begin_public_branch_recv_state(&mut self) -> kernel::PublicOpLease {
        self.call_lease_op(self.ops().begin_public_branch_recv_state)
    }
}

struct PollBoundary<T, E, F: FnMut()> {
    out: Poll<Result<T, E>>,
    admission: bool,
    interrupt: F,
}

impl<T, E, F: FnMut()> Drop for PollBoundary<T, E, F> {
    fn drop(&mut self) {
        if matches!(self.out, Poll::Ready(Err(_))) || (!self.admission && self.out.is_ready()) {
            (self.interrupt)();
        }
    }
}

impl<'e, 'r, const ROLE: u8, D: Copy> super::target::OperationTarget<'e, 'r, ROLE, D> {
    /// Raw callbacks publish into an initialized Pending slot before any further
    /// drain or wake. If publication was terminal, an unwind records interruption
    /// before dropping the owned result. Normal return moves the result out.
    fn poll_at_boundary<T, E>(
        &mut self,
        admission: bool,
        dispatch: impl FnOnce(
            &carrier::EndpointOps,
            core::ptr::NonNull<()>,
            carrier::OperationHandle,
            *mut Poll<Result<T, E>>,
        ),
    ) -> Poll<Result<T, E>> {
        let (ptr, handle) = self.parts();
        // SAFETY: the exclusive target borrow keeps the immutable vtable installed
        // for this operation. Changing its local discriminant does not change ptr.
        let ops = unsafe { ptr.as_ref().ops() };
        let mut boundary = PollBoundary {
            out: Poll::Pending,
            admission,
            interrupt: || self.interrupt(),
        };
        dispatch(ops, ptr.cast(), handle, &raw mut boundary.out);
        core::mem::replace(&mut boundary.out, Poll::Pending)
    }
    #[inline]
    pub(super) fn poll_recv(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        validate: for<'a> fn(Payload<'a>) -> Result<(), CodecError>,
        cx: &mut Context<'_>,
    ) -> Poll<RecvResult<carrier::RawRecvOutput>> {
        self.poll_at_boundary(false, |ops, ptr, handle, out| {
            // SAFETY: the unique borrow selects this live carrier. The output
            // slot is initialized and remains valid throughout the callback.
            unsafe {
                (ops.poll_recv)(carrier::RecvPollRequest {
                    ptr,
                    handle,
                    logical_label,
                    payload_kind,
                    validate,
                    cx,
                    out,
                });
            }
        })
    }

    #[inline]
    pub(super) fn poll_offer(&mut self, cx: &mut Context<'_>) -> Poll<RecvResult<u8>> {
        self.poll_at_boundary(false, |ops, ptr, handle, out| {
            // SAFETY: the live operation target and output slot span this call.
            unsafe { (ops.poll_offer)(ptr, handle, cx, out) }
        })
    }

    #[inline]
    pub(super) fn poll_branch_recv(
        &mut self,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        validate: for<'a> fn(Payload<'a>) -> Result<(), CodecError>,
        cx: &mut Context<'_>,
    ) -> Poll<RecvResult<carrier::RawRecvOutput>> {
        self.poll_at_boundary(false, |ops, ptr, handle, out| {
            // SAFETY: the unique borrow selects this live carrier. The output
            // slot is initialized and remains valid throughout the callback.
            unsafe {
                (ops.poll_branch_recv)(carrier::BranchRecvPollRequest {
                    ptr,
                    handle,
                    logical_label,
                    payload_kind,
                    validate,
                    cx,
                    out,
                });
            }
        })
    }

    #[inline]
    pub(crate) fn poll_send_admission(
        &mut self,
        waiters: carrier::WaiterTransfer,
    ) -> Poll<SendResult<()>> {
        self.poll_at_boundary(true, |ops, ptr, handle, out| {
            // SAFETY: the erased slot has the type selected by this send callback.
            unsafe { (ops.poll_send_admission)(ptr, handle, waiters, out.cast()) }
        })
    }

    #[inline]
    pub(crate) fn poll_send(
        &mut self,
        cx: &mut Context<'_>,
        waiters: carrier::WaiterTransfer,
    ) -> Poll<SendResult<kernel::SendCommitOutcome<'r>>> {
        self.poll_at_boundary(false, |ops, ptr, handle, out| {
            // SAFETY: the erased slot has the type selected by this send callback.
            unsafe { (ops.poll_send)(ptr, handle, cx, waiters, out.cast()) }
        })
    }
}
