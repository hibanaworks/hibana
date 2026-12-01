//! Run the production cursor exporter without compiling the unrelated library tests.
use crate::global::{
    compiled::images::RoleDescriptorRef,
    const_dsl::ScopeId,
    event_program::LocalEventProgram,
    program::Projectable,
    typestate::{
        EventCursor, EventCursorState, LocalAction, LocalConflict, RelocatableResidentLaneStep,
        state_index_to_usize,
    },
};
use std::{boxed::Box, mem::MaybeUninit, vec, vec::Vec};

include!("production_cursor.rs");

#[path = "lean_proof_export.rs"]
mod lean_proof_export;
