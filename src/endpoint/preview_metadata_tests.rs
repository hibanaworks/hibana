use super::proof_snapshot::{actor_snapshot, observation_source, preview_query_work, view_tag};
use crate::{
    g,
    global::compiled::images::RoleDescriptorRef,
    runtime::{SessionKitStorage, ids::SessionId, program::project},
    test_support::{
        lean_choreo::LeanChoreo, lean_descriptor::descriptor_source, transport::TestTransport,
    },
};

#[cfg(not(miri))]
#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn preview_metadata_endpoint_keeps_the_nested_receive_and_reduces_source_reads()
-> Result<(), crate::EndpointError> {
    type Leaf<const LABEL: u8> = g::Send<0, 1, g::Msg<LABEL, u32>>;
    type Body = g::Route<g::Route<g::Route<g::Route<Leaf<1>, Leaf<2>>, Leaf<3>>, Leaf<4>>, Leaf<5>>;
    let protocol = g::Program::<Body>::new();
    let sender_program = project::<0>(&protocol);
    let receiver_program = project::<1>(&protocol);
    let image = receiver_program.role_image_ref();
    let network = TestTransport::new();
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    let sid = SessionId::new(1986);
    let mut sender = rv.enter(sid, &sender_program).unwrap();
    let mut receiver = rv.enter(sid, &receiver_program).unwrap();
    sender.send::<g::Msg<1, u32>>(&41).await?;
    let (header, payload) = network.queued_frame(1);
    // SAFETY: receiver retains its live TestTransport actor throughout this test.
    let before = unsafe { actor_snapshot(&receiver) };
    let first = unsafe { preview_query_work::<TestTransport>(view_tag(&receiver)) };
    assert_eq!(receiver.recv::<g::Msg<1, u32>>().await?, 41);
    let last = unsafe { preview_query_work::<TestTransport>(view_tag(&receiver)) };
    let after = unsafe { actor_snapshot(&receiver) };
    let old = last[0] - first[0];
    let cached = last[1] - first[1];
    let comparisons = last[2] - first[2];
    assert!(
        old > cached,
        "actual Endpoint must reuse preview source metadata"
    );
    assert!(cached != 0 && comparisons != 0);
    assert!(network.queue_is_empty());
    assert!(before.steps.iter().all(|step| !step.done));
    assert_eq!(after.steps.iter().filter(|step| step.done).count(), 1);
    std::println!(
        "HIBANA_PREVIEW_METADATA_WORK={{\"kind\":\"actual_endpoint\",\"case\":\"nested_receive\",\"comparisons\":{comparisons},\"old_source_lookups\":{old},\"new_source_lookups\":{cached},\"callback_trace_equal\":true}}"
    );
    if let Some(output) = std::env::var_os("HIBANA_PREVIEW_METADATA_PROOF") {
        let source = std::format!(
            r#"import Hibana.ActorCommitHistory
open Hibana
set_option maxRecDepth 10000
def protocol : Choreo := {}
def image : RustDescriptorImage := {}
def before : ActorProgressObservation := {}
def after : ActorProgressObservation := {}
def wire : OwnedWireObservation := {{ session := {}, lane := {}, sender := {}, receiver := {}, frameLabel := {}, payload := {:?} }}
def record : ActorCommitRecord := {{ step := {{ pathIndex := 0, event := 0, view := 1, before, after }}, wire }}
theorem actualCommit : record.check image protocol {} = true := by decide
theorem previewSourceReadsReduced : {} < {} := by decide
"#,
            Body::lean_source(),
            descriptor_source(RoleDescriptorRef::from_resident(image)),
            observation_source(&before),
            observation_source(&after),
            header.session().raw(),
            header.lane(),
            header.source_role(),
            header.target_role(),
            header.label().raw(),
            payload,
            sid.raw(),
            cached,
            old
        );
        std::fs::write(output, source).unwrap();
    }
    Ok(())
}
