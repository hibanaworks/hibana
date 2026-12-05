//! Safe helpers for endpoint lane/port transport access.

use core::{
    ptr::NonNull,
    task::{Context, Poll},
};

use crate::{
    endpoint::{RecvError, RecvResult, SendError},
    rendezvous::port::Port,
    transport::{
        Outgoing, Transport, TransportError,
        wire::{Payload, WireEncode},
    },
};

pub(crate) use crate::rendezvous::port::{
    FrameMismatch, FrameObservation, PreambleFrame, PreambleObservation, ReceivedFrame,
};

#[derive(Clone, Copy)]
pub(super) struct FrameExpectation {
    pub(super) session_raw: u32,
    pub(super) lane_wire: u8,
    pub(super) source_role: u8,
    pub(super) target_role: u8,
    pub(super) label: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct RawSendPayload {
    ptr: NonNull<()>,
    encode: unsafe fn(*const (), &mut [u8]) -> Result<usize, crate::transport::wire::CodecError>,
}

pub(crate) enum SendInput {
    Payload(RawSendPayload),
    Endpoint(crate::endpoint::transfer::EndpointTransfer),
}

impl SendInput {
    fn encode_into(
        &self,
        eff: crate::eff::EffIndex,
        scratch: &mut [u8],
    ) -> Result<usize, SendError> {
        match self {
            Self::Payload(payload) => payload.encode_into(scratch),
            Self::Endpoint(transfer) => {
                let out = scratch.get_mut(..3).ok_or(SendError::Codec(
                    crate::transport::wire::CodecError::Malformed,
                ))?;
                // SAFETY: the send future retains this affine owner until
                // the operation commits or cancels. Only its role and static
                // source occurrence are encoded; local addresses stay local.
                let role = unsafe { transfer.ptr.as_ref() }.role();
                out.copy_from_slice(&crate::endpoint::transfer::wire_envelope(
                    role,
                    eff.dense_ordinal() as u16,
                ));
                Ok(3)
            }
        }
    }
}

pub(crate) struct PendingRecv {
    port_key: Option<*const ()>,
}

impl PendingRecv {
    #[inline]
    pub(super) const fn new() -> Self {
        Self { port_key: None }
    }

    #[inline]
    fn clear(&mut self) {
        self.port_key = None;
    }

    #[inline]
    fn port_key_for<'r, T>(port: &Port<'r, T>) -> *const ()
    where
        T: Transport + 'r,
    {
        core::ptr::from_ref(port).cast()
    }

    #[inline]
    fn begin_poll<'r, T>(&mut self, port: &Port<'r, T>)
    where
        T: Transport + 'r,
    {
        let port_key = Self::port_key_for(port);
        if self.port_key != Some(port_key) {
            self.clear();
        }
        if port.has_unresolved_recv_frame() {
            crate::invariant();
        }
        self.port_key = Some(port_key);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SendIoState {
    Unpolled,
    /// The transport has not seen the frame; synchronous preparation can call user code.
    BeforeTransport,
    TransportPending,
    /// Entering the callback consumes the previous Pending evidence. Until
    /// it returns, the transport may already have taken or delivered its frame.
    PollingTransport,
    /// The transport accepted; local commit is still in progress.
    Accepted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SendCarrier {
    Local,
    Transport,
}

// The encoder input is needed only before the carrier first parks. Afterwards
// the immutable parked frame is the complete source for a retry. The separate
// commit plan retains any transferred endpoint identity until commit or cancel.
enum SendPayload<'r> {
    Initial(SendInput),
    Parked(Option<crate::rendezvous::core::StoredSendFrame<'r>>),
}

impl SendPayload<'_> {
    fn initial(&self) -> &SendInput {
        let Self::Initial(input) = self else {
            crate::invariant()
        };
        input
    }

    fn parked_bytes(&self) -> &[u8] {
        let Self::Parked(frame) = self else {
            crate::invariant()
        };
        frame.as_ref().map_or(&[], |frame| frame.bytes())
    }
}

pub(super) struct PendingSend<'r> {
    payload: SendPayload<'r>,
    meta: crate::transport::SendMeta,
    carrier: SendCarrier,
    state: SendIoState,
}

impl PendingSend<'_> {
    #[inline]
    pub(super) const fn new(
        payload: SendInput,
        meta: crate::transport::SendMeta,
        carrier: SendCarrier,
    ) -> Self {
        Self {
            payload: SendPayload::Initial(payload),
            meta,
            carrier,
            state: SendIoState::Unpolled,
        }
    }

    #[inline]
    pub(super) fn begin_pretransport(&mut self) {
        if self.state == SendIoState::Unpolled {
            self.state = SendIoState::BeforeTransport;
        }
    }

    #[inline]
    pub(super) fn end_pretransport(&mut self) {
        if self.state == SendIoState::BeforeTransport {
            self.state = SendIoState::Unpolled;
        }
    }

    /// Preparation interrupted before submission owns the original frame and plan.
    /// A subsequent poll can encode it again; Drop owes no transport cancellation.
    pub(super) fn restore_after_unwind(&mut self) -> bool {
        if self.state == SendIoState::BeforeTransport {
            self.state = SendIoState::Unpolled;
            return true;
        }
        self.transport_is_pending()
    }

    #[inline]
    pub(super) fn transport_is_pending(&self) -> bool {
        matches!(self.state, SendIoState::TransportPending)
    }

    pub(super) fn acceptance_may_be_unpublished(&self) -> bool {
        matches!(
            self.state,
            SendIoState::PollingTransport | SendIoState::Accepted
        )
    }
}

impl RawSendPayload {
    #[inline(always)]
    pub(crate) fn from_typed<P: WireEncode>(payload: &P) -> Self {
        Self {
            ptr: NonNull::from(payload).cast(),
            encode: crate::transport::wire::erased_encoder::<P>(),
        }
    }

    #[inline(always)]
    pub(crate) fn encode_into(self, scratch: &mut [u8]) -> Result<usize, SendError> {
        let ptr = self.ptr.as_ptr().cast_const();
        // SAFETY: `from_typed` stores the encoder matching the erased payload
        // pointer, and the public send future moves that pair into staging once.
        let encoded_len = unsafe { (self.encode)(ptr, scratch) }.map_err(SendError::Codec)?;
        if encoded_len > scratch.len() {
            return Err(SendError::Codec(
                crate::transport::wire::CodecError::Malformed,
            ));
        }
        Ok(encoded_len)
    }
}

/// # Safety
///
/// `payload` must point into endpoint-resident storage that remains valid for
/// the returned lifetime. Callers must not use this to extend a borrow from a
/// stack-local buffer, transport-owned pending buffer, or any storage that can be
/// retired before `'a` ends.
#[inline]
pub(crate) unsafe fn endpoint_resident_payload<'a>(payload: Payload<'_>) -> Payload<'a> {
    // SAFETY: caller guarantees the payload bytes live in endpoint-resident
    // storage for the returned lifetime.
    let bytes = unsafe { &*(payload.as_bytes() as *const [u8]) };
    Payload::new(bytes)
}

pub(super) fn poll_recv_frame<'r, T>(
    pending: &mut PendingRecv,
    port: &Port<'r, T>,
    expected: FrameExpectation,
    cx: &mut Context<'_>,
) -> Poll<RecvResult<ReceivedFrame<'r>>>
where
    T: Transport + 'r,
{
    let (payload, observed, resolution) =
        match poll_recv_payload(pending, port, expected.session_raw, cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Ok(frame)) => frame,
            Poll::Ready(Err(err)) => return Poll::Ready(Err(RecvError::Transport(err))),
        };
    let Some(observation) = observed else {
        return Poll::Ready(Ok(ReceivedFrame::from_descriptor_checked_payload(
            port,
            payload,
            expected.source_role,
            expected.label,
        )
        .with_resolution(resolution)));
    };
    if let Some(kind) = observation.mismatch_expected(
        expected.session_raw,
        expected.lane_wire,
        expected.source_role,
        expected.target_role,
        expected.label,
    ) {
        resolution.discard();
        emit_transport_mismatch_observation(
            port,
            expected.session_raw,
            expected.lane_wire,
            FrameMismatch::new(observation, kind),
        );
        return Poll::Ready(Err(RecvError::PhaseInvariant));
    }
    let frame = PreambleFrame::from_accepted_payload(port, payload, observation)
        .with_resolution(resolution);
    match frame.accept_parts(
        expected.session_raw,
        expected.target_role,
        expected.source_role,
        expected.label,
    ) {
        Ok(frame) => {
            emit_transport_frame_observation(port, observation);
            Poll::Ready(Ok(frame))
        }
        Err(mismatch) => {
            emit_transport_mismatch_observation(
                port,
                expected.session_raw,
                expected.lane_wire,
                mismatch,
            );
            Poll::Ready(Err(RecvError::PhaseInvariant))
        }
    }
}

pub(super) fn poll_recv_frame_preamble<'r, T>(
    pending: &mut PendingRecv,
    port: &Port<'r, T>,
    expected_session_raw: u32,
    expected_lane_wire: u8,
    expected_target_role: u8,
    cx: &mut Context<'_>,
) -> Poll<RecvResult<PreambleFrame<'r>>>
where
    T: Transport + 'r,
{
    let (payload, observed, resolution) =
        match poll_recv_payload(pending, port, expected_session_raw, cx) {
            Poll::Pending => return Poll::Pending,
            Poll::Ready(Ok(frame)) => frame,
            Poll::Ready(Err(err)) => return Poll::Ready(Err(RecvError::Transport(err))),
        };
    if let Some(observation) = observed
        && let Some(kind) = observation.mismatch_preamble(
            expected_session_raw,
            expected_lane_wire,
            expected_target_role,
        )
    {
        resolution.discard();
        emit_transport_mismatch_observation(
            port,
            expected_session_raw,
            expected_lane_wire,
            FrameMismatch::new(observation, kind),
        );
        return Poll::Ready(Err(RecvError::PhaseInvariant));
    }
    match observed {
        Some(observed) => Poll::Ready(Ok(PreambleFrame::from_accepted_payload(
            port, payload, observed,
        )
        .with_resolution(resolution))),
        None => {
            Poll::Ready(Ok(PreambleFrame::from_deterministic_payload(port, payload)
                .with_resolution(resolution)))
        }
    }
}

type ObservedPayload<'r> = (
    Payload<'r>,
    Option<FrameObservation>,
    crate::transport::RecvResolution<'r>,
);

fn poll_recv_payload<'r, T>(
    pending: &mut PendingRecv,
    port: &Port<'r, T>,
    session_raw: u32,
    cx: &mut Context<'_>,
) -> Poll<Result<ObservedPayload<'r>, TransportError>>
where
    T: Transport + 'r,
{
    pending.begin_poll(port);
    let transport = port.transport();
    let rx_ptr = port.rx_ptr();
    let poll =
        port.with_transport_callback(crate::session::types::SessionId::new(session_raw), || {
            // SAFETY: Port owns the lane's Rx. No frame receipt is outstanding,
            // and PendingRecv serializes in-flight polls by port identity.
            unsafe { transport.poll_recv(&mut *rx_ptr, cx) }
        });
    match poll {
        Poll::Pending => Poll::Pending,
        Poll::Ready(Err(err)) => {
            pending.clear();
            Poll::Ready(Err(err))
        }
        Poll::Ready(Ok(received)) => {
            received.resolution().preview();
            let observed = received
                .evidence()
                .frame_header()
                .map(FrameObservation::from_header);
            pending.clear();
            Poll::Ready(Ok((received.payload(), observed, received.resolution())))
        }
    }
}

#[cold]
#[inline(never)]
fn emit_transport_mismatch_observation<'r, T>(
    port: &Port<'r, T>,
    expected_session_raw: u32,
    expected_lane_wire: u8,
    mismatch: FrameMismatch,
) where
    T: Transport + 'r,
{
    let event = mismatch.tap_event(expected_session_raw, expected_lane_wire);
    crate::observe::core::emit(port.tap(), event);
}

#[cold]
#[inline(never)]
fn emit_transport_frame_observation<'r, T>(port: &Port<'r, T>, observation: FrameObservation)
where
    T: Transport + 'r,
{
    let event = crate::rendezvous::port::transport_frame_tap_event(observation);
    crate::observe::core::emit(port.tap(), event);
}

#[inline]
pub(super) fn poll_send_outgoing<'r, T>(
    kernel: &mut super::core::OperationKernel<'_, 'r, T>,
    io: &mut super::core::PendingSendIo<'r>,
    observation: crate::observe::core::TapEvent,
    cx: &mut Context<'_>,
) -> Poll<Result<(), SendError>>
where
    T: Transport + 'r,
{
    let lane_idx = io.lane_idx();
    let pending = &mut io.transport;
    if pending.carrier == SendCarrier::Local {
        if pending.transport_is_pending() {
            crate::invariant();
        }
        let mut unit_payload = [];
        pending
            .payload
            .initial()
            .encode_into(pending.meta.eff_index, &mut unit_payload)?;
        return kernel.revalidate_send_after_callback(io);
    }
    let rv = kernel.port_for_lane(lane_idx).rendezvous();
    let Some(mut scratch_lease) = rv.try_scratch_lease() else {
        cx.waker().wake_by_ref();
        return Poll::Pending;
    };
    let retry = pending.transport_is_pending();
    let mut initial = (!retry).then(|| rv.send_scratch(&mut scratch_lease));
    let encoded_len = if retry {
        pending.payload.parked_bytes().len()
    } else {
        pending.payload.initial().encode_into(
            pending.meta.eff_index,
            crate::invariant_some(initial.as_mut()).bytes,
        )?
    };
    // Encoding can run caller code that drops a sibling or faults this run.
    // Apply callback effects before giving its bytes to the transport.
    core::task::ready!(kernel.revalidate_send_after_callback(io))?;
    // A synchronous recorder can retire a sibling before the wire accepts
    // the frame. Apply those retirements before borrowing the Tx handle.
    if kernel.port_for_lane(lane_idx).tap().push(observation) {
        core::task::ready!(kernel.revalidate_send_after_callback(io))?;
    }
    let pending = &mut io.transport;
    let port = kernel.port_for_lane(lane_idx);
    let outgoing = Outgoing {
        meta: pending.meta,
        payload: Payload::new(if retry {
            pending.payload.parked_bytes()
        } else {
            &crate::invariant_some(initial.as_ref()).bytes[..encoded_len]
        }),
    };
    let transport = port.transport();
    let tx_ptr = port.tx_ptr();
    pending.state = SendIoState::PollingTransport;
    let poll = unsafe {
        // SAFETY: the scoped scratch lease keeps `outgoing` stable for this call,
        // and `Port` owns the lane-local Tx handle. The transport signature cannot
        // retain this mutable handle borrow or the independent outgoing borrow
        // in its longer-lived Tx state. A later poll starts a fresh borrow.
        transport.poll_send(&mut *tx_ptr, outgoing, cx)
    };
    match poll {
        Poll::Pending => {
            pending.state = SendIoState::TransportPending;
            if !retry {
                let saved = if encoded_len == 0 {
                    None
                } else if let Some(frame) = crate::invariant_some(initial).park(encoded_len) {
                    Some(frame)
                } else {
                    // The transport may have staged bytes even when there is
                    // insufficient slab capacity to retain a retry image.
                    cancel_send_outgoing(pending, port, kernel.context.sid);
                    return Poll::Ready(Err(SendError::Transport(TransportError::Capacity)));
                };
                pending.payload = SendPayload::Parked(saved);
            }
            Poll::Pending
        }
        Poll::Ready(Ok(())) => {
            pending.state = SendIoState::Accepted;
            Poll::Ready(Ok(()))
        }
        Poll::Ready(Err(error)) => {
            pending.state = SendIoState::Unpolled;
            Poll::Ready(Err(SendError::Transport(error)))
        }
    }
}

#[inline]
pub(super) fn cancel_send_outgoing<'r, T>(
    pending: &mut PendingSend<'_>,
    port: &Port<'r, T>,
    sid: crate::session::types::SessionId,
) where
    T: Transport + 'r,
{
    if !pending.transport_is_pending() {
        return;
    }
    let transport = port.transport();
    let tx_ptr = port.tx_ptr();
    pending.state = SendIoState::Unpolled;
    port.with_transport_callback(sid, || {
        // SAFETY: the pending state records an armed transport poll and this
        // port owns its lane-local Tx handle. The state was detached before
        // external cancellation, preventing duplicate reentrant cleanup.
        unsafe { transport.cancel_send(&mut *tx_ptr) };
    });
}

#[cfg(test)]
mod tests {
    use super::RawSendPayload;
    use crate::{
        endpoint::SendError,
        transport::wire::{CodecError, WireEncode},
    };

    struct OversizedLength;

    impl WireEncode for OversizedLength {
        fn encode_into(&self, out: &mut [u8]) -> Result<usize, CodecError> {
            Ok(out.len() + 1)
        }
    }

    #[test]
    fn erased_encoder_rejects_length_beyond_scratch() {
        let payload = OversizedLength;
        let mut scratch = [0u8; 1];
        let result = RawSendPayload::from_typed(&payload).encode_into(&mut scratch);

        assert!(matches!(
            result,
            Err(SendError::Codec(CodecError::Malformed))
        ));
    }
}
