use super::{
    NonNull, OperationHandle, OutSlot, Poll, RawRecvOutput, RecvPollRequest, WaiterTransfer,
};
impl<'cfg, T> crate::runtime::SessionKit<'cfg, T>
where
    T: crate::transport::Transport + 'cfg,
{
    pub(super) unsafe fn init_public_recv_state_raw(
        ptr: NonNull<()>,
        handle: OperationHandle,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
    ) -> crate::endpoint::kernel::PublicOpLease {
        unsafe {
            // SAFETY: recv-state initialization owns the carrier endpoint slot
            // selected by `handle` and installs only public recv state.
            Self::initialize_public_lease(ptr, handle, LeaseSource::Fresh, |kernel| {
                kernel.init_public_recv_state(logical_label, payload_kind)
            })
        }
    }

    pub(super) unsafe fn poll_recv_public_endpoint(request: RecvPollRequest<'_, '_>) {
        let RecvPollRequest {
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
            // SAFETY: endpoint recv polling owns the carrier endpoint slot
            // selected by `handle`; validation and payload staging stay inside
            // this recv poll callback.
            Self::with_public_endpoint_mut_publish::<'cfg, _, _>(
                ptr,
                handle,
                Poll::Ready(Err(crate::endpoint::RecvError::Transport(
                    crate::transport::TransportError::Failed,
                ))),
                |kernel| match kernel.poll_public_recv(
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
            // SAFETY: the kernel borrow ended; this receive still retains its
            // carrier Endpoint while other logical views are notified.
            unsafe { Self::wake_public_actor_waiters(ptr, handle.endpoint) };
        }
    }
}

/// A branch conversion already owns the preview before it calls into the actor.
pub(super) enum LeaseSource {
    Fresh,
    Preview,
}

struct InitializingLease<F: Fn()> {
    held: bool,
    defer: F,
}

impl<F: Fn()> Drop for InitializingLease<F> {
    fn drop(&mut self) {
        if self.held {
            (self.defer)();
        }
    }
}

impl<'cfg, T: crate::transport::Transport + 'cfg> crate::runtime::SessionKit<'cfg, T> {
    /// Keep responsibility for a new lease until the future can take it.
    /// Both the post-drain and wake notifications can unwind after acquisition.
    pub(super) unsafe fn initialize_public_lease(
        ptr: NonNull<()>,
        handle: OperationHandle,
        source: LeaseSource,
        initialize: impl FnOnce(
            &mut crate::endpoint::kernel::OperationKernel<'_, 'cfg, T>,
        ) -> crate::endpoint::kernel::PublicOpLease,
    ) -> crate::endpoint::kernel::PublicOpLease {
        use crate::endpoint::kernel::PublicOpLease;
        // SAFETY: the caller supplies the same live, exclusively borrowed target.
        unsafe {
            Self::initialize_public_lease_with_result(
                ptr,
                handle,
                source,
                PublicOpLease::Rejected,
                |lease| *lease == PublicOpLease::Held,
                initialize,
            )
        }
    }

    /// Common responsibility guard for eager constructors. Poll-based send
    /// acquisition instead publishes its ownership directly to the live future.
    pub(super) unsafe fn initialize_public_lease_with_result<R>(
        ptr: NonNull<()>,
        handle: OperationHandle,
        source: LeaseSource,
        missing: R,
        is_held: impl Fn(&R) -> bool,
        initialize: impl FnOnce(&mut crate::endpoint::kernel::OperationKernel<'_, 'cfg, T>) -> R,
    ) -> R {
        let mut pending = InitializingLease {
            held: matches!(source, LeaseSource::Preview),
            // SAFETY: the constructor keeps the endpoint borrowed throughout this
            // call. Only an inherited preview or a newly held lease needs release.
            defer: || unsafe {
                // Enqueuing cannot invoke the transport that just unwound.
                Self::defer_public_release_raw(ptr, handle);
            },
        };
        let result = unsafe {
            Self::with_public_endpoint_mut::<'cfg, _>(ptr, handle, missing, |kernel| {
                let result = initialize(kernel);
                if is_held(&result) {
                    pending.held = true;
                }
                result
            })
        };
        let release_preview = pending.held && !is_held(&result);
        pending.held = false;
        if release_preview {
            // SAFETY: a rejected conversion still owns the original preview.
            // This is a normal return, so it can drain and notify immediately.
            unsafe { Self::release_public_operation_raw(ptr, handle) };
        }
        result
    }
}
