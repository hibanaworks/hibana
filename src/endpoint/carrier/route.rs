use super::{
    BranchRecvPollRequest, Context, NonNull, OperationHandle, OutSlot, Poll, RawRecvOutput,
    WaiterTransfer,
};
impl<'cfg, T> crate::runtime::SessionKit<'cfg, T>
where
    T: crate::transport::Transport + 'cfg,
{
    pub(super) unsafe fn init_public_offer_state_raw(
        ptr: NonNull<()>,
        handle: OperationHandle,
    ) -> crate::endpoint::kernel::PublicOpLease {
        unsafe {
            // SAFETY: offer-state initialization owns the carrier endpoint slot
            // selected by `handle` and installs only the public offer state.
            Self::initialize_public_lease(
                ptr,
                handle,
                super::recv::LeaseSource::Fresh,
                |endpoint| endpoint.init_public_offer_state(),
            )
        }
    }

    pub(super) unsafe fn begin_public_branch_recv_state_raw(
        ptr: NonNull<()>,
        handle: OperationHandle,
    ) -> crate::endpoint::kernel::PublicOpLease {
        unsafe {
            // SAFETY: branch-recv decode initialization owns the carrier
            // endpoint slot selected by `handle` and arms only public decode
            // state.
            Self::initialize_public_lease(
                ptr,
                handle,
                super::recv::LeaseSource::Preview,
                |kernel| kernel.begin_public_branch_recv_state(),
            )
        }
    }

    pub(super) unsafe fn poll_offer_public_endpoint(
        ptr: NonNull<()>,
        handle: OperationHandle,
        cx: &mut Context<'_>,
        out: *mut Poll<crate::endpoint::RecvResult<u8>>,
    ) {
        let mut waiters = WaiterTransfer::with_replacement(cx.waker());
        unsafe {
            // SAFETY: offer polling owns the carrier endpoint slot selected by
            // `handle`; the route label poll result is copied into the out slot
            // after the callback returns.
            Self::with_public_endpoint_mut_publish::<'cfg, _, _>(
                ptr,
                handle,
                Poll::Ready(Err(crate::endpoint::RecvError::Transport(
                    crate::transport::TransportError::Failed,
                ))),
                |kernel| kernel.poll_public_offer(cx, &mut waiters),
                |poll| {
                    OutSlot::new(out).write(poll);
                },
            )
        };
    }

    pub(super) unsafe fn poll_branch_recv_public_endpoint(request: BranchRecvPollRequest<'_, '_>) {
        let BranchRecvPollRequest {
            ptr,
            handle,
            logical_label,
            payload_kind,
            validate,
            cx,
            out,
        } = request;
        let mut waiters = WaiterTransfer::with_replacement(cx.waker());
        let should_wake = unsafe {
            // SAFETY: branch recv polling owns the carrier endpoint slot
            // selected by `handle`; validation and payload staging stay inside
            // this decode poll callback.
            Self::with_public_endpoint_mut_publish::<'cfg, _, _>(
                ptr,
                handle,
                Poll::Ready(Err(crate::endpoint::RecvError::Transport(
                    crate::transport::TransportError::Failed,
                ))),
                |kernel| match kernel.poll_public_branch_recv(
                    logical_label,
                    payload_kind,
                    validate,
                    cx,
                    &mut waiters,
                ) {
                    Poll::Pending => Poll::Pending,
                    Poll::Ready(Ok(payload)) => {
                        Poll::Ready(Ok(RawRecvOutput::from_kernel(payload)))
                    }
                    Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
                },
                |poll| {
                    let should_wake = poll.is_ready();
                    OutSlot::new(out).write(poll);
                    should_wake
                },
            )
        };
        if should_wake {
            // SAFETY: branch receive has committed and released its kernel
            // borrow; the consumed branch still retains the carrier Endpoint.
            unsafe { Self::wake_public_actor_waiters(ptr, handle.endpoint) };
        }
    }
}
