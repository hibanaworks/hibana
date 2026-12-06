//! Logical views retain their public identity while using one checked actor image.
use super::*;
use crate::runtime::{program::project, tap};
use std::vec::Vec;

#[test]
fn actor_sharing_preserves_logical_views_and_separates_other_actors() {
    type Steps = g::Seq<g::Send<0, 1, Loan>, g::Send<0, 2, OtherLoan>>;
    let global = g::Program::<Steps>::new();
    let owner = project::<0>(&global);
    let first = project::<10>(&global);
    let second = project::<11>(&global);
    let recipient = project::<1>(&global);

    let shared = owner.role_image_ref();
    assert!(core::ptr::eq(shared, first.role_image_ref()));
    assert!(core::ptr::eq(shared, second.role_image_ref()));
    assert!(!core::ptr::eq(shared, recipient.role_image_ref()));
    assert_eq!(shared.role(), 0);
    assert_eq!(shared.local_step_count(), 2);
    assert_eq!(recipient.role_image_ref().role(), 1);

    // The requested logical view remains part of every public observation.
    let owner_rows = tap::projected(&owner).collect::<Vec<_>>();
    let first_rows = tap::projected(&first).collect::<Vec<_>>();
    let second_rows = tap::projected(&second).collect::<Vec<_>>();
    assert_eq!(owner_rows[0].causal_key(), 0);
    assert_eq!(first_rows[0].causal_key(), 10);
    assert_eq!(second_rows[0].causal_key(), 11);
    for (owner, (first, second)) in owner_rows
        .iter()
        .zip(first_rows.iter().zip(second_rows.iter()))
    {
        assert_eq!(owner.id(), first.id());
        assert_eq!(owner.id(), second.id());
        assert_eq!(
            (owner.ts(), owner.arg0(), owner.arg1()),
            (first.ts(), first.arg0(), first.arg1())
        );
        assert_eq!(
            (owner.ts(), owner.arg0(), owner.arg1()),
            (second.ts(), second.arg0(), second.arg1())
        );
    }
    assert_eq!(owner_rows.len(), first_rows.len());
    assert_eq!(owner_rows.len(), second_rows.len());
}

#[test]
fn actor_sharing_keeps_source_and_capacity_in_the_image_key() {
    type First = g::Send<0, 1, Loan>;
    type Second = g::Send<0, 1, g::Msg<9, Endpoint<'static, 10>>>;
    let first = RoleProjection::<10, First, 8>::IMAGE_REF;
    let second = RoleProjection::<10, Second, 8>::IMAGE_REF;
    let larger = RoleProjection::<10, First, 16>::IMAGE_REF;
    assert_eq!(first.role(), second.role());
    assert_eq!(first.program().event_atom_at(0).label, 1);
    assert_eq!(second.program().event_atom_at(0).label, 9);
    assert!(!core::ptr::eq(first, second));
    assert_eq!(first.local_step_count(), larger.local_step_count());
    assert_eq!(first.columns().blob_len(), larger.columns().blob_len());
    let first_bytes = RoleDescriptorRef::from_resident(first);
    let larger_bytes = RoleDescriptorRef::from_resident(larger);
    for offset in 0..first.columns().blob_len() {
        assert_eq!(
            first_bytes.proof_byte_at(offset),
            larger_bytes.proof_byte_at(offset)
        );
    }
}

#[test]
fn actor_sharing_covers_the_largest_actor_id() {
    type HighLoan = g::Msg<1, Endpoint<'static, 254>>;
    let global = g::send::<255, 1, HighLoan>();
    let owner = project::<255>(&global);
    let resource = project::<254>(&global);
    assert_eq!(owner.role_image_ref().role(), 255);
    assert!(core::ptr::eq(
        owner.role_image_ref(),
        resource.role_image_ref()
    ));
    assert_eq!(
        tap::projected(&owner).next().unwrap().causal_key(),
        u16::MAX
    );
    assert_eq!(
        tap::projected(&resource).next().unwrap().causal_key(),
        u16::MAX - 1
    );
}

#[test]
fn actor_sharing_preserves_foreign_row_rejection() {
    use crate::global::{
        const_dsl::ScopeId, event_program::LocalEventProgram, typestate::EventBlocker,
    };

    let global = g::Program::<DbLoan>::new();
    let owner = project::<0>(&global);
    let resource = project::<10>(&global);
    let recipient = project::<1>(&global);
    let foreign = project::<0>(&g::send::<0, 1, g::Msg<9, Endpoint<'static, 10>>>());
    let owner_rows = LocalEventProgram::from_rows(owner.role_image_ref());
    let resource_rows = LocalEventProgram::from_rows(resource.role_image_ref());
    let recipient_rows = LocalEventProgram::from_rows(recipient.role_image_ref());
    let foreign_rows = LocalEventProgram::from_rows(foreign.role_image_ref());
    assert!(owner_rows.contains_row(resource_rows.event_row_at(0).unwrap()));
    assert!(!owner_rows.contains_row(recipient_rows.event_row_at(0).unwrap()));
    assert!(!owner_rows.contains_row(foreign_rows.event_row_at(0).unwrap()));
    with_cursor(owner.role_image_ref(), |cursor| {
        let canonical = cursor
            .event_eligibility(
                owner_rows.event_row_at(0).unwrap(),
                ScopeId::none(),
                &mut |_, _| None,
            )
            .unwrap();
        assert_eq!(
            cursor.event_eligibility(
                resource_rows.event_row_at(0).unwrap(),
                ScopeId::none(),
                &mut |_, _| None,
            ),
            Ok(canonical),
        );
        for foreign in [&recipient_rows, &foreign_rows] {
            assert_eq!(
                cursor.event_eligibility(
                    foreign.event_row_at(0).unwrap(),
                    ScopeId::none(),
                    &mut |_, _| None,
                ),
                Err(EventBlocker::Invariant),
            );
        }
        assert_eq!(
            cursor.event_eligibility(
                owner_rows.event_row_at(0).unwrap(),
                ScopeId::none(),
                &mut |_, _| None,
            ),
            Ok(canonical),
        );
    });
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn actor_sharing_keeps_endpoint_progress_independent_between_sessions()
-> core::result::Result<(), hibana::EndpointError> {
    use crate::{
        endpoint::proof_snapshot::actor_snapshot,
        runtime::{SessionKitStorage, ids::SessionId},
        test_support::transport::TestTransport,
    };

    type Steps = g::Seq<g::Send<0, 1, Read>, g::Seq<g::Send<10, 1, Value>, g::Send<0, 1, Loan>>>;
    let global = g::Program::<Steps>::new();
    let owner_program = project::<0>(&global);
    let resource_program = project::<10>(&global);
    let recipient_program = project::<1>(&global);
    assert!(core::ptr::eq(
        owner_program.role_image_ref(),
        resource_program.role_image_ref()
    ));

    {
        let mut slab = std::vec![0; 128 * 1024];
        let mut second_slab = std::vec![0; 128 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let mut second_storage = SessionKitStorage::uninit();
        let network = TestTransport::new();
        let rv = storage
            .init()
            .rendezvous(&mut slab, network.clone())
            .unwrap();
        // A physical resource binding is affine across sessions. The second
        // runtime owns distinct resources while sharing the immutable image.
        let second_rv = second_storage
            .init()
            .rendezvous(&mut second_slab, TestTransport::new())
            .unwrap();
        let first_session = SessionId::new(9101);
        let second_session = SessionId::new(9102);
        let mut first_owner = rv.enter(first_session, &owner_program).unwrap();
        let mut first_resource = rv.enter(first_session, &resource_program).unwrap();
        let mut first_recipient = rv.enter(first_session, &recipient_program).unwrap();
        let mut second_owner = second_rv.enter(second_session, &owner_program).unwrap();
        let mut second_resource = second_rv.enter(second_session, &resource_program).unwrap();
        let mut second_recipient = second_rv.enter(second_session, &recipient_program).unwrap();

        // SAFETY: all endpoints are live, attached with TestTransport, and no
        // operation is pending while the read-only snapshots acquire a lease.
        let second_before = unsafe { actor_snapshot(&second_owner) };
        let second_resource_before = unsafe { actor_snapshot(&second_resource) };
        assert_eq!(second_before, second_resource_before);
        #[cfg(not(miri))]
        let owner_before = unsafe { actor_snapshot(&first_owner) };
        first_owner.send::<Read>(&7).await.unwrap();
        #[cfg(not(miri))]
        let owner_after = unsafe { actor_snapshot(&first_owner) };
        #[cfg(not(miri))]
        let owner_wire = network.queued_frame(1);
        assert_eq!(first_recipient.recv::<Read>().await.unwrap(), 7);
        #[cfg(not(miri))]
        let resource_before = unsafe { actor_snapshot(&first_resource) };
        first_resource.send::<Value>(&11).await.unwrap();
        #[cfg(not(miri))]
        let resource_after = unsafe { actor_snapshot(&first_resource) };
        #[cfg(not(miri))]
        let resource_wire = network.queued_frame(1);
        assert_eq!(first_recipient.recv::<Value>().await.unwrap(), 11);
        let first_after = unsafe { actor_snapshot(&first_owner) };
        let second_after = unsafe { actor_snapshot(&second_owner) };
        assert!(first_after.completion_mutations > second_before.completion_mutations);
        assert_eq!(second_before, second_after);
        first_owner.send::<Loan>(first_resource).await.unwrap();
        drop(first_recipient.recv::<Loan>().await.unwrap());
        assert_eq!(second_before, unsafe { actor_snapshot(&second_owner) });

        // The second session still performs its own initial operations.
        second_owner.send::<Read>(&70).await.unwrap();
        assert_eq!(second_recipient.recv::<Read>().await.unwrap(), 70);
        second_resource.send::<Value>(&110).await.unwrap();
        assert_eq!(second_recipient.recv::<Value>().await.unwrap(), 110);
        second_owner.send::<Loan>(second_resource).await.unwrap();
        drop(second_recipient.recv::<Loan>().await.unwrap());

        #[cfg(not(miri))]
        if let Some(output) = std::env::var_os("HIBANA_ACTOR_SHARING_PROOF") {
            use crate::{
                endpoint::proof_snapshot::observation_source,
                test_support::{lean_choreo::LeanChoreo, lean_descriptor::descriptor_source},
            };
            let image = owner_program.role_image_ref();
            let mut source = std::format!(
                r#"import Hibana.ActorCommitHistory
open Hibana
-- Exact shared immutable image and typed source from the actual Endpoint test.
-- These two messages have ordinary wire payloads. ActorCommitRecord.check
-- checks their source-bound progress, not the ordinary payload bytes or codec.
def protocol : Choreo := {}
def image : RustDescriptorImage := {}
def session : Nat := {}
"#,
                Steps::lean_source(),
                descriptor_source(RoleDescriptorRef::from_resident(image)),
                first_session.raw(),
            );
            for (name, view, before, after, (header, payload)) in [
                ("ownerRead", 0u8, &owner_before, &owner_after, &owner_wire),
                (
                    "resourceValue",
                    10u8,
                    &resource_before,
                    &resource_after,
                    &resource_wire,
                ),
            ] {
                for snapshot in [before, after] {
                    assert_eq!(snapshot.actor, image.role());
                    assert_eq!(snapshot.steps.len(), image.local_step_count());
                    for (index, step) in snapshot.steps.iter().enumerate() {
                        assert_eq!(step.action, image.local_step_node(index).unwrap().action());
                    }
                }
                let changes = before
                    .steps
                    .iter()
                    .zip(&after.steps)
                    .enumerate()
                    .filter_map(|(index, (old, new))| (old.done != new.done).then_some(index))
                    .collect::<Vec<_>>();
                assert_eq!(changes.len(), 1);
                let event = changes[0];
                assert!(!before.steps[event].done && after.steps[event].done);
                assert_eq!(after.steps[event].view, view);
                assert_eq!(header.session(), first_session);
                assert_eq!(header.source_role(), view);
                let wrong_view = if view == 0 { 10 } else { 0 };
                source.push_str(&std::format!(
                    r#"def {name}Before : ActorProgressObservation := {}
def {name}After : ActorProgressObservation := {}
def {name}Wire : OwnedWireObservation := {{ session := {}, lane := {}, sender := {}, receiver := {}, frameLabel := {}, payload := {:?} }}
def {name} : ActorCommitRecord := {{ step := {{ pathIndex := 0, event := {event}, view := {view}, before := {name}Before, after := {name}After }}, wire := {name}Wire }}
theorem {name}Checked : {name}.check image protocol session = true := by decide
theorem {name}SourceOrdered : {name}.step.SourceOrdered image protocol :=
  accepted_actor_commit_matches_source_progress (checked_record_is_a_checked_commit {name}Checked)
theorem {name}WrongViewRejected :
  ({{ {name} with step := {{ {name}.step with view := {wrong_view} }} }} : ActorCommitRecord).check image protocol session = false := by decide
theorem {name}MissingProgressRejected :
  ({{ {name} with step := {{ {name}.step with after := {{ {name}.step.after with steps := {name}.step.before.steps }} }} }} : ActorCommitRecord).check image protocol session = false := by decide
"#,
                    observation_source(before),
                    observation_source(after),
                    header.session().raw(),
                    header.lane(),
                    header.source_role(),
                    header.target_role(),
                    header.label().raw(),
                    payload,
                ));
            }
            source.push_str(
                "theorem actualTwoViewHistory :\n  \
                 actorCommitHistoryCheck image protocol session ownerReadBefore resourceValueAfter \
                 [ownerRead, resourceValue] = true := by decide\n",
            );
            std::fs::write(output, source).unwrap();
        }
    }

    Ok(())
}
