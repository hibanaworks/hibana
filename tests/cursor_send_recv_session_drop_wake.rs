mod common;
#[path = "support/frame_payload.rs"]
mod frame_payload;

use core::{
    future::Future,
    task::{Context, Poll, Waker},
};

use frame_payload::FramePayload;

#[path = "cursor_send_recv/receive_initialization_unwind.rs"]
mod receive_initialization_unwind;
#[path = "cursor_send_recv/session_drop_wake.rs"]
mod session_drop_wake;
#[cfg(all(panic = "unwind", target_has_atomic = "8"))]
#[path = "cursor_send_recv/staged_ingress_unwind.rs"]
mod staged_ingress_unwind;
#[cfg(panic = "unwind")]
#[path = "cursor_send_recv/transport_recv_unwind.rs"]
mod transport_recv_unwind;

use common::TestTransport;
use hibana::{
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::{RoleProgram, project},
    },
};

#[path = "cursor_send_recv/live_drop_unwind.rs"]
mod live_drop_unwind;
