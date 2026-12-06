//! The shared verdict belongs only to the canonical source/program pair.
use super::{ActorProjection, ProgramProjection, check, check_canonical};
use crate::{
    Endpoint, g,
    global::{
        compiled::images::{CompiledProgramRef, RoleDescriptorRef},
        const_dsl::ScopeId,
        role_program::RoleImageRef,
        typestate::LocalAction,
    },
};

type Loan = g::Msg<1, Endpoint<'static, 10>>;
type Work = g::Msg<2, u64>;
type OtherWork = g::Msg<3, u64>;
type Lend = g::Send<0, 1, Loan>;
type Remote = g::Send<2, 3, Work>;

const fn copy_local<const N: usize>(image: &'static RoleImageRef) -> [u8; N] {
    assert!(image.columns().blob_len() == N);
    let descriptor = RoleDescriptorRef::from_resident(image);
    let mut bytes = [0; N];
    let mut offset = 0;
    while offset < N {
        bytes[offset] = descriptor.proof_byte_at(offset);
        offset += 1;
    }
    bytes
}

fn assert_same_local_bytes(first: &'static RoleImageRef, second: &'static RoleImageRef) {
    assert_eq!(first.role(), second.role());
    assert_eq!(first.local_step_count(), second.local_step_count());
    assert_eq!(first.columns().blob_len(), second.columns().blob_len());
    let first_descriptor = RoleDescriptorRef::from_resident(first);
    let second_descriptor = RoleDescriptorRef::from_resident(second);
    for offset in 0..first.columns().blob_len() {
        assert_eq!(
            first_descriptor.proof_byte_at(offset),
            second_descriptor.proof_byte_at(offset),
            "local byte {offset}",
        );
    }
}

#[test]
fn canonical_agreement_preserves_aliases_actors_and_capacities() {
    type Steps = g::Seq<Lend, g::Seq<g::Send<10, 2, Work>, g::Send<1, 0, Loan>>>;
    const SMALL: bool = check_canonical::<0, Steps, 8>();
    const LARGE: bool = check_canonical::<0, Steps, 16>();
    const { assert!(SMALL && LARGE) };
    assert!(check_canonical::<1, Steps, 8>());
    assert!(check_canonical::<2, Steps, 8>());
    const { assert!(ProgramProjection::<Steps, 8>::SOURCE_AGREEMENT) };
    const { assert!(ProgramProjection::<Steps, 16>::SOURCE_AGREEMENT) };
    let owner = super::super::RoleProjection::<0, Steps, 8>::IMAGE_REF;
    let resource = super::super::RoleProjection::<10, Steps, 8>::IMAGE_REF;
    let larger = &ActorProjection::<0, Steps, 16>::IMAGE_REF;
    assert!(core::ptr::eq(owner, resource));
    assert!(check::<Steps, 8>(owner));
    assert!(check::<Steps, 16>(larger));
    // Capacity is part of the construction key, not a content mismatch.
    assert!(check::<Steps, 8>(larger));
    assert_same_local_bytes(owner, larger);
    assert!(
        owner
            .program()
            .same_image(&ProgramProjection::<Steps, 8>::PROGRAM_REF)
    );
}

#[test]
fn canonical_agreement_keeps_conditional_actor_decisions() {
    type Steps = g::Seq<
        g::Route<g::Send<0, 1, g::Msg<0, ()>>, g::Send<0, 1, g::Msg<1, Endpoint<'static, 3>>>>,
        g::Seq<g::Send<1, 0, g::Msg<2, ()>>, g::Send<3, 0, g::Msg<3, ()>>>,
    >;
    const OWNER: bool = check_canonical::<0, Steps, 16>();
    const RECIPIENT: bool = check_canonical::<1, Steps, 16>();
    const { assert!(OWNER && RECIPIENT) };
    assert!(ProgramProjection::<Steps, 16>::PROGRAM_REF.actor_decision_count() > 0);
    assert!(check::<Steps, 16>(
        &ActorProjection::<0, Steps, 16>::IMAGE_REF
    ));
    assert!(check::<Steps, 16>(
        &ActorProjection::<1, Steps, 16>::IMAGE_REF
    ));
}

#[test]
fn canonical_agreement_preserves_the_non_delegation_shortcut() {
    type Steps = g::Send<0, 1, Work>;
    type Foreign = g::Send<2, 3, OtherWork>;
    const CANONICAL: bool = check_canonical::<0, Steps, 8>();
    assert!(ProgramProjection::<Steps, 8>::SOURCE.actors().is_none());
    const { assert!(CANONICAL) };
    const { assert!(ProgramProjection::<Steps, 8>::SOURCE_AGREEMENT) };
    // This checker historically returns true when the typed source has no
    // actor metadata; sharing must not silently change that contract.
    assert!(check::<Steps, 8>(
        &ActorProjection::<2, Foreign, 8>::IMAGE_REF
    ));
}

#[test]
fn general_check_rejects_a_changed_global_event_outside_the_actor() {
    type Steps = g::Seq<Lend, Remote>;
    type Foreign = g::Seq<Lend, g::Send<2, 3, OtherWork>>;
    let original = &ActorProjection::<0, Steps, 8>::IMAGE_REF;
    let foreign = &ActorProjection::<0, Foreign, 8>::IMAGE_REF;
    assert_same_local_bytes(original, foreign);
    const { assert!(ProgramProjection::<Steps, 8>::SOURCE_AGREEMENT) };
    const { assert!(ProgramProjection::<Foreign, 8>::SOURCE_AGREEMENT) };
    assert!(check::<Steps, 8>(original));
    assert!(check::<Foreign, 8>(foreign));
    assert!(!check::<Steps, 8>(foreign));
    assert!(!check::<Foreign, 8>(original));
}

#[test]
fn general_check_rejects_different_scope_bounds_with_equal_counts() {
    type Next = g::Send<4, 5, OtherWork>;
    type Last = g::Send<6, 7, g::Msg<4, ()>>;
    type Steps = g::Seq<Lend, g::Par<g::Seq<Remote, Next>, Last>>;
    type Foreign = g::Seq<Lend, g::Seq<Remote, g::Par<Next, Last>>>;
    let original = &ActorProjection::<0, Steps, 16>::IMAGE_REF;
    let foreign = &ActorProjection::<0, Foreign, 16>::IMAGE_REF;
    let source = original.program();
    let changed = foreign.program();
    assert_eq!(source.columns.atom_count(), changed.columns.atom_count());
    assert_eq!(source.source_scope_count(), 1);
    assert_eq!(changed.source_scope_count(), 1);
    assert_eq!(
        source.actor_decision_count(),
        changed.actor_decision_count()
    );
    for event in 0..source.columns.atom_count() {
        let left = source.event_atom_at(event);
        let right = changed.event_atom_at(event);
        assert_eq!(
            (left.from, left.to, left.label, left.payload),
            (right.from, right.to, right.label, right.payload),
        );
        assert_eq!(
            source.actor_binding_at(event),
            changed.actor_binding_at(event)
        );
    }
    assert_ne!(
        source.source_scope_bounds(ScopeId::parallel(0)),
        changed.source_scope_bounds(ScopeId::parallel(0)),
    );
    assert!(check::<Steps, 16>(original));
    assert!(check::<Foreign, 16>(foreign));
    assert!(!check::<Steps, 16>(foreign));
    assert!(!check::<Foreign, 16>(original));
}

#[test]
fn general_check_rejects_a_different_remote_actor_binding() {
    type Steps = g::Seq<Lend, Remote>;
    const ORIGINAL: &RoleImageRef = &ActorProjection::<0, Steps, 8>::IMAGE_REF;
    const PROGRAM: &CompiledProgramRef = ORIGINAL.program();
    const PROGRAM_N: usize = PROGRAM.proof_blob_len();
    const LOCAL_N: usize = ORIGINAL.columns().blob_len();
    const LOCAL: [u8; LOCAL_N] = copy_local(ORIGINAL);
    const CHANGED_BYTES: [u8; PROGRAM_N] = {
        assert!(PROGRAM.source_scope_count() == 0);
        assert!(PROGRAM.columns.route_resolver_count() == 0);
        assert!(PROGRAM.actor_decision_count() == 0);
        let mut bytes = [0; PROGRAM_N];
        let mut offset = 0;
        while offset < PROGRAM_N {
            bytes[offset] = PROGRAM.proof_byte_at(offset);
            offset += 1;
        }
        // No scope/resolver indexes follow this program. Its owned header is
        // two u16 values, followed by one [sender, receiver] u16 pair per atom.
        let bindings =
            PROGRAM.columns.route_participants().end_offset(1) + core::mem::size_of::<[u16; 2]>();
        let remote_receiver = bindings + core::mem::size_of::<[u16; 2]>() + 2;
        assert!(bytes[remote_receiver] == 3 && bytes[remote_receiver + 1] == 0);
        bytes[remote_receiver] = 4;
        bytes
    };
    // The bytes remain a structurally valid program, and the selected actor's
    // resident image remains valid. Only translation from Steps is wrong.
    const CHANGED_PROGRAM: CompiledProgramRef =
        CompiledProgramRef::compact(PROGRAM.facts, PROGRAM.columns, &CHANGED_BYTES);
    const CHANGED: RoleImageRef = RoleImageRef::new(
        &CHANGED_PROGRAM,
        ORIGINAL.role(),
        ORIGINAL.facts(),
        ORIGINAL.columns(),
        &LOCAL,
    );
    assert_same_local_bytes(ORIGINAL, &CHANGED);
    assert_eq!(PROGRAM.actor_binding_at(1), Some([2, 3]));
    assert_eq!(CHANGED_PROGRAM.actor_binding_at(1), Some([2, 4]));
    const { assert!(ProgramProjection::<Steps, 8>::SOURCE_AGREEMENT) };
    assert!(check::<Steps, 8>(ORIGINAL));
    assert!(!check::<Steps, 8>(&CHANGED));
}

#[test]
fn general_check_still_rejects_source_counts_before_reading_local_coordinates() {
    type Foreign = g::Seq<Remote, Lend>;
    let foreign = &ActorProjection::<0, Foreign, 8>::IMAGE_REF;
    assert!(matches!(
        foreign.local_step_node(0).unwrap().action(),
        LocalAction::Send { eff_index, .. } if eff_index.dense_ordinal() == 1
    ));
    assert!(check::<Foreign, 8>(foreign));
    // Event 1 has no actor reference in Lend's one-event source. The source
    // count mismatch must return false before the local validator queries it.
    assert!(!check::<Lend, 8>(foreign));
}
