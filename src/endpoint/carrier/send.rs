use super::{Context, NonNull, OperationHandle, OutSlot, Poll, SendAcquisition, WaiterTransfer};
impl<'cfg, T> crate::runtime::SessionKit<'cfg, T>
where
    T: crate::transport::Transport + 'cfg,
{
    pub(super) unsafe fn init_public_send_state_raw(
        ptr: NonNull<()>,
        handle: OperationHandle,
        logical_label: u8,
        payload_kind: crate::eff::EventPayload,
        acquisition: SendAcquisition<'_>,
    ) -> crate::endpoint::SendResult<()> {
        unsafe {
            // SAFETY: send-state initialization owns the carrier endpoint slot
            // selected by `handle`; the frontend retains the payload lifetime.
            let missing = Err(crate::endpoint::SendError::Transport(
                crate::transport::TransportError::Failed,
            ));
            if acquisition.eager_branch {
                Self::initialize_public_lease_with_result(
                    ptr,
                    handle,
                    super::recv::LeaseSource::Preview,
                    missing,
                    |result| result.is_ok(),
                    |kernel| {
                        kernel.init_public_send_state(logical_label, payload_kind, acquisition)
                    },
                )
            } else {
                Self::with_public_endpoint_mut::<'cfg, _>(ptr, handle, missing, |kernel| {
                    kernel.init_public_send_state(logical_label, payload_kind, acquisition)
                })
            }
        }
    }

    pub(super) unsafe fn poll_send_public_endpoint(
        ptr: NonNull<()>,
        handle: OperationHandle,
        cx: &mut Context<'_>,
        mut waiters: WaiterTransfer,
        out: *mut (),
    ) {
        let should_wake = unsafe {
            // SAFETY: send polling owns the carrier endpoint slot selected by
            // `handle`; the result is written to `out` after the callback returns.
            Self::with_public_endpoint_mut_publish::<'cfg, _, _>(
                ptr,
                handle,
                Poll::Ready(Err(crate::endpoint::SendError::Transport(
                    crate::transport::TransportError::Failed,
                ))),
                |kernel| kernel.poll_public_send(cx, &mut waiters),
                |poll| {
                    let should_wake = poll.is_ready();
                    OutSlot::erased::<
                        Poll<
                            crate::endpoint::SendResult<
                                crate::endpoint::kernel::SendCommitOutcome<'cfg>,
                            >,
                        >,
                    >(out)
                    .write(poll);
                    should_wake
                },
            )
        };
        if should_wake {
            // SAFETY: the carrier borrow above ended; the send future still
            // retains this issued Endpoint and its runtime lifetime.
            unsafe { Self::wake_public_actor_waiters(ptr, handle.endpoint) };
        }
    }

    pub(super) unsafe fn poll_send_admission_public_endpoint(
        ptr: NonNull<()>,
        handle: OperationHandle,
        mut waiters: WaiterTransfer,
        out: *mut (),
    ) {
        // SAFETY: the issued handle selects the uniquely borrowed operation.
        // The input belongs to the same resident send used by normal poll.
        let should_wake = unsafe {
            Self::with_public_endpoint_mut_publish::<'cfg, _, _>(
                ptr,
                handle,
                Poll::Ready(Err(crate::endpoint::SendError::Transport(
                    crate::transport::TransportError::Failed,
                ))),
                |kernel| kernel.poll_public_send_admission(&mut waiters),
                |poll| {
                    let should_wake = matches!(poll, Poll::Ready(Err(_)));
                    OutSlot::erased::<Poll<crate::endpoint::SendResult<()>>>(out).write(poll);
                    should_wake
                },
            )
        };
        if should_wake {
            // SAFETY: the carrier borrow ended before waking other views.
            unsafe { Self::wake_public_actor_waiters(ptr, handle.endpoint) };
        }
    }
}
