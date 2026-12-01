use crate::transport::{TransportError, wire::CodecError};
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EndpointOp {
    Send,
    Recv,
    Offer,
    Par,
}

/// An error from an Endpoint or branch operation.
///
/// Its `Display` and `Debug` output identify the failed operation and cause.
/// `is_unavailable()` identifies a declared receive or borrowed-payload send
/// refused without consuming a frame or publishing progress. That
/// rejection leaves the run usable.
/// Protocol violations after admission and transport failures fault the run.
/// Starting another run requires fresh transport state that excludes frames
/// from the previous run.
#[derive(Clone, Copy)]
pub struct EndpointError {
    op: EndpointOp,
    kind: EndpointErrorKind,
}

impl fmt::Debug for EndpointError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("EndpointError");
        debug.field("operation", &self.op_name());
        debug.field("kind", &self.kind).finish()
    }
}

impl EndpointError {
    /// Whether this call was unavailable without consuming its input.
    ///
    /// No frame was consumed or sent and no progress or authority was published.
    /// A caller can return this rejection to its input source and continue with
    /// another permitted call. A call waiting only on an independently usable
    /// co-resident view stays Pending.
    /// A failed owned send does not restore its moved Endpoint and remains
    /// terminal; it is never reported as unavailable.
    pub const fn is_unavailable(&self) -> bool {
        matches!(self.kind, EndpointErrorKind::Unavailable)
    }

    /// A terminal kernel poll was published before a notification or payload decoder unwound.
    /// The frame or transferred right may already have been committed.
    pub const fn is_interrupted(&self) -> bool {
        matches!(self.kind, EndpointErrorKind::Interrupted)
    }

    #[inline]
    pub(super) fn new<E>(op: EndpointOp, error: E) -> Self
    where
        EndpointErrorKind: From<E>,
    {
        Self {
            op,
            kind: EndpointErrorKind::from(error),
        }
    }

    #[inline]
    const fn op_name(&self) -> &'static str {
        match self.op {
            EndpointOp::Send => "send",
            EndpointOp::Recv => "recv",
            EndpointOp::Offer => "offer",
            EndpointOp::Par => "par",
        }
    }
}

/// Endpoint progress failure kind independent of the public call boundary.
#[derive(Clone, Copy)]
pub(super) enum EndpointErrorKind {
    Unavailable,
    Interrupted,
    Codec(CodecError),
    Transport(TransportError),
    OutOfOrder,
    PhaseInvariant,
    LabelMismatch {
        expected: u8,
        actual: u8,
    },
    PayloadMismatch {
        expected: crate::eff::EventPayload,
        actual: crate::eff::EventPayload,
    },
    ResolverReject {
        resolver_id: u16,
    },
    SessionFault(crate::rendezvous::SessionFaultKind),
}

impl fmt::Debug for EndpointErrorKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => formatter.write_str("Unavailable"),
            Self::Interrupted => formatter.write_str("Interrupted"),
            Self::Codec(error) => formatter.debug_tuple("Codec").field(error).finish(),
            Self::Transport(error) => formatter.debug_tuple("Transport").field(error).finish(),
            Self::PhaseInvariant => formatter.write_str("PhaseInvariant"),
            Self::OutOfOrder => formatter.write_str("OutOfOrder"),
            Self::LabelMismatch { expected, actual } => formatter
                .debug_struct("LabelMismatch")
                .field("expected", expected)
                .field("actual", actual)
                .finish(),
            Self::PayloadMismatch { expected, actual } => formatter
                .debug_struct("PayloadMismatch")
                .field("expected", expected)
                .field("actual", actual)
                .finish(),
            Self::ResolverReject { resolver_id } => formatter
                .debug_struct("ResolverReject")
                .field("resolver_id", resolver_id)
                .finish(),
            Self::SessionFault(kind) => formatter.debug_tuple("SessionFault").field(kind).finish(),
        }
    }
}

impl From<SendError> for EndpointErrorKind {
    #[inline]
    fn from(error: SendError) -> Self {
        match error {
            SendError::Codec(error) => Self::Codec(error),
            SendError::Unavailable => Self::Unavailable,
            SendError::Interrupted => Self::Interrupted,
            SendError::Transport(error) => Self::Transport(error),
            SendError::PhaseInvariant => Self::PhaseInvariant,
            SendError::OutOfOrder => Self::OutOfOrder,
            SendError::LabelMismatch { expected, actual } => {
                Self::LabelMismatch { expected, actual }
            }
            SendError::PayloadMismatch { expected, actual } => {
                Self::PayloadMismatch { expected, actual }
            }
            SendError::ResolverReject { resolver_id } => Self::ResolverReject { resolver_id },
            SendError::SessionFault(kind) => Self::SessionFault(kind),
        }
    }
}

impl From<RecvError> for EndpointErrorKind {
    #[inline]
    fn from(error: RecvError) -> Self {
        match error {
            RecvError::Unavailable => Self::Unavailable,
            RecvError::Interrupted => Self::Interrupted,
            RecvError::Transport(error) => Self::Transport(error),
            RecvError::Codec(error) => Self::Codec(error),
            RecvError::PhaseInvariant => Self::PhaseInvariant,
            RecvError::OutOfOrder => Self::OutOfOrder,
            RecvError::LabelMismatch { expected, actual } => {
                Self::LabelMismatch { expected, actual }
            }
            RecvError::PayloadMismatch { expected, actual } => {
                Self::PayloadMismatch { expected, actual }
            }
            RecvError::ResolverReject { resolver_id } => Self::ResolverReject { resolver_id },
            RecvError::SessionFault(kind) => Self::SessionFault(kind),
        }
    }
}

/// Errors surfaced inside the endpoint send kernel.
#[derive(Clone, Copy, Debug)]
pub(crate) enum SendError {
    /// A completed borrowed-payload contract was rejected before I/O.
    Unavailable,
    Interrupted,
    /// Payload encoding failed.
    Codec(CodecError),
    /// Transport returned an error while transmitting the frame.
    Transport(TransportError),
    /// A preceding operation on this view or its owned payload is unfinished.
    OutOfOrder,
    /// Endpoint typestate or descriptor facts did not permit this send.
    PhaseInvariant,
    /// Attempted to send a message whose label does not match the typestate step.
    LabelMismatch {
        expected: u8,
        actual: u8,
    },
    /// Attempted to send a payload schema that differs from the choreography.
    PayloadMismatch {
        expected: crate::eff::EventPayload,
        actual: crate::eff::EventPayload,
    },
    /// Resolver rejected the send operation.
    ResolverReject {
        resolver_id: u16,
    },
    /// Current session generation has terminal fault evidence.
    SessionFault(crate::rendezvous::SessionFaultKind),
}

/// Errors surfaced inside the endpoint receive/decode kernel.
#[derive(Clone, Copy, Debug)]
pub(crate) enum RecvError {
    /// A declared receive was rejected before any transport was polled.
    Unavailable,
    Interrupted,
    /// Transport returned an error while awaiting the next frame.
    Transport(TransportError),
    /// Payload decoding failed.
    Codec(CodecError),
    /// A preceding operation on this view is unfinished.
    OutOfOrder,
    /// Endpoint typestate or descriptor facts did not permit this receive.
    PhaseInvariant,
    /// Choreography logical label did not match the projected typestate step.
    LabelMismatch {
        expected: u8,
        actual: u8,
    },
    /// Requested payload schema differed from the projected choreography.
    PayloadMismatch {
        expected: crate::eff::EventPayload,
        actual: crate::eff::EventPayload,
    },
    /// Resolver rejected the receive operation.
    ResolverReject {
        resolver_id: u16,
    },
    /// Current session generation has terminal fault evidence.
    SessionFault(crate::rendezvous::SessionFaultKind),
}

pub(crate) type SendResult<T> = core::result::Result<T, SendError>;

pub(crate) type RecvResult<T> = core::result::Result<T, RecvError>;
