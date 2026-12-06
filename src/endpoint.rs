//! Role-local endpoint facade.
//!
//! An [`Endpoint`] is the app-facing affine executor for one projected role. It
//! is created by [`crate::runtime::SessionKit`] and then advanced with the
//! role-local operations: [`Endpoint::send`], [`Endpoint::recv`],
//! [`Endpoint::offer`], [`RouteBranch::send`], and [`RouteBranch::recv`].
//!
//! `offer` is a non-consuming route preview.
//! Committed progress happens when a send, receive, or route branch first-step
//! operation succeeds.
//! Committed endpoint failures return [`EndpointError`] as diagnostic evidence
//! and poison the current session generation; they do not authorize hidden
//! alternate progress.
//! Successful sends, receives, and route branch first-step operations consume
//! progress. An unpolled send publishes no progress. Dropping a transport-pending send
//! cancels its staging. An interrupted send with uncertain acceptance faults the local run.
//!
//! # Unsafe Owner Contract
//!
//! This module owns only the app-facing raw future and route-branch handles.
//! Unsafe operations dereference the carrier header installed by the rendezvous
//! endpoint owner; the endpoint borrow guarantees exclusive role-local access,
//! and every raw future either completes, restores preview state, or fails fast
//! on post-ready reuse.

/// Affine endpoint helpers.
pub(crate) mod affine;
mod branch;
/// Crate-private carrier owners for internal endpoint type packs.
pub(crate) mod carrier;
mod error;
mod futures;
/// Endpoint kernel implementation.
pub(crate) mod kernel;
mod ops;
mod owner;
mod parallel;
#[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
mod preview_metadata_tests;
#[cfg(all(test, any(hibana_repo_tests, hibana_generated_protocols)))]
pub(crate) mod proof_snapshot;
mod public_types;
#[cfg(all(test, hibana_repo_tests, hibana_profile))]
mod runtime_work_tests;
/// Send future.
pub(crate) mod send;
/// Endpoint session binding helpers.
pub(crate) mod session;
pub(crate) mod target;
#[cfg(all(test, hibana_repo_tests))]
mod tests;
// Generated inputs exercise the same public operations while reading the
// existing passive borrow/slot observations. No production observer API.
#[cfg(all(test, hibana_generated_protocols))]
mod generated_protocol_shapes {
    // Each generated fixture uses a different subset of this common prelude.
    #[allow(unused_imports)]
    use std::{
        borrow::ToOwned,
        boxed::Box,
        format, panic,
        string::{String, ToString},
        vec,
        vec::Vec,
    };
    include!(env!("HIBANA_GENERATED_PROTOCOL_SHAPES"));
}
mod peers;
mod transfer;

pub use self::error::EndpointError;
pub(crate) use self::error::{EndpointOp, RecvError, RecvResult, SendError, SendResult};
pub use self::parallel::EndpointBorrow;
pub use self::peers::EndpointPeers;
pub use self::public_types::{Endpoint, RouteBranch};
pub use self::send::SendRequest;
