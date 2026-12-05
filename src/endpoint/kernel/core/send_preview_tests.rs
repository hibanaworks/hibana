use crate::{
    Endpoint, g,
    runtime::{SessionKitStorage, ids::SessionId, program::project, resolver::ResolverRef},
    test_support::transport::TestTransport,
};

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_send_before_its_remaining_receive_does_not_invoke_the_resolver()
-> core::result::Result<(), hibana::EndpointError> {
    type Start = g::Msg<10, ()>;
    type Need = g::Msg<11, ()>;
    type Left = g::Msg<12, ()>;
    type Right = g::Msg<13, ()>;
    let global = g::seq(
        g::seq(g::send::<0, 1, Start>(), g::send::<2, 1, Need>()),
        g::route(g::send::<1, 0, Left>(), g::send::<1, 0, Right>()).resolve::<17>(),
    );
    let owner_program = project::<0>(&global);
    let worker_program = project::<1>(&global);
    let network = TestTransport::new();
    let mut owner_slab = [0; 32 * 1024];
    let mut worker_slab = [0; 32 * 1024];
    let mut owner_storage = SessionKitStorage::uninit();
    let mut worker_storage = SessionKitStorage::uninit();
    let owner_runtime = owner_storage
        .init()
        .rendezvous(&mut owner_slab, network.clone())
        .unwrap();
    let worker_runtime = worker_storage
        .init()
        .rendezvous(&mut worker_slab, network.clone())
        .unwrap();
    worker_runtime
        .set_resolver(
            &worker_program,
            ResolverRef::<17>::decision_state(&(), |_| {
                panic!("resolver invoked before its required receive")
            }),
        )
        .unwrap();
    let session = SessionId::new(1700);
    let mut owner = owner_runtime.enter(session, &owner_program).unwrap();
    let mut worker = worker_runtime.enter(session, &worker_program).unwrap();
    async {
        owner.send::<Start>(&()).await.unwrap();
        worker.recv::<Start>().await.unwrap();
        let result = (worker.send::<Left>(&())).await;
        assert!(
            result.is_err(),
            "send before the required receive was accepted"
        );
    }
    .await;
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_received_endpoint_does_not_enable_the_later_resolver_before_its_receive()
-> core::result::Result<(), hibana::EndpointError> {
    type Loan<'r> = g::Msg<10, Endpoint<'r, 3>>;
    type Need = g::Msg<11, ()>;
    type Left = g::Msg<12, ()>;
    type Right = g::Msg<13, ()>;
    let global = g::seq(
        g::seq(g::send::<0, 1, Loan>(), g::send::<2, 1, Need>()),
        g::route(g::send::<1, 0, Left>(), g::send::<1, 0, Right>()).resolve::<17>(),
    );
    let owner_program = project::<0>(&global);
    let worker_program = project::<1>(&global);
    let resource_program = project::<3>(&global);
    let network = TestTransport::new();
    let mut owner_slab = [0; 32 * 1024];
    let mut worker_slab = [0; 32 * 1024];
    let mut owner_storage = SessionKitStorage::uninit();
    let mut worker_storage = SessionKitStorage::uninit();
    let owner_runtime = owner_storage
        .init()
        .rendezvous(&mut owner_slab, network.clone())
        .unwrap();
    let worker_runtime = worker_storage
        .init()
        .rendezvous(&mut worker_slab, network.clone())
        .unwrap();
    worker_runtime
        .set_resolver(
            &worker_program,
            ResolverRef::<17>::decision_state(&(), |_| {
                panic!("resolver invoked before its post-delegation receive")
            }),
        )
        .unwrap();
    let session = SessionId::new(1701);
    let mut owner = owner_runtime.enter(session, &owner_program).unwrap();
    let mut worker = worker_runtime.enter(session, &worker_program).unwrap();
    let resource = owner_runtime.enter(session, &resource_program).unwrap();
    async {
        owner.send::<Loan>(resource).await.unwrap();
        let _resource = worker.recv::<Loan>().await.unwrap();
        let result = (worker.send::<Left>(&())).await;
        assert!(
            result.is_err(),
            "send before the required receive was accepted"
        );
    }
    .await;
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_later_parallel_contract_cannot_reject_the_delegated_choice_entry()
-> core::result::Result<(), hibana::EndpointError> {
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type Shared = g::Msg<1, ()>;
    type NotifyOwner = g::Msg<2, ()>;
    type NotifyPeer = g::Msg<4, ()>;
    type OtherStart = g::Msg<6, ()>;
    type OtherNotice = g::Msg<7, ()>;
    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::route(
                g::seq(
                    g::send::<3, 2, Shared>(),
                    g::seq(
                        g::send::<3, 0, NotifyOwner>(),
                        g::seq(
                            g::send::<3, 2, Shared>(),
                            g::seq(g::send::<1, 2, NotifyPeer>(), g::send::<2, 3, Shared>()),
                        ),
                    ),
                ),
                g::seq(
                    g::send::<3, 2, OtherStart>(),
                    g::seq(
                        g::send::<3, 0, OtherNotice>(),
                        g::par(
                            g::seq(g::send::<3, 2, Shared>(), g::send::<2, 3, Shared>()),
                            g::seq(g::send::<3, 2, Shared>(), g::send::<2, 3, Shared>()),
                        ),
                    ),
                ),
            ),
            g::send::<1, 0, Loan>(),
        ),
    );
    let owner_program = project::<0>(&global);
    let worker_program = project::<1>(&global);
    let peer_program = project::<2>(&global);
    let resource_program = project::<3>(&global);
    let network = TestTransport::new();
    let mut slabs = [[0; 32 * 1024]; 3];
    let [owner_slab, worker_slab, peer_slab] = &mut slabs;
    let [mut owner_storage, mut worker_storage, mut peer_storage] =
        [const { SessionKitStorage::uninit() }; 3];
    let owner_runtime = owner_storage
        .init()
        .rendezvous(owner_slab, network.clone())
        .unwrap();
    let worker_runtime = worker_storage
        .init()
        .rendezvous(worker_slab, network.clone())
        .unwrap();
    let peer_runtime = peer_storage
        .init()
        .rendezvous(peer_slab, network.clone())
        .unwrap();
    let session = SessionId::new(1702);
    let mut owner = owner_runtime.enter(session, &owner_program).unwrap();
    let mut worker = worker_runtime.enter(session, &worker_program).unwrap();
    let mut peer = peer_runtime.enter(session, &peer_program).unwrap();
    let resource = owner_runtime.enter(session, &resource_program).unwrap();

    owner.send::<Loan>(resource).await?;
    let mut resource = worker.recv::<Loan>().await?;
    resource.send::<Shared>(&()).await?;
    peer.offer().await?.recv::<Shared>().await?;
    resource.send::<NotifyOwner>(&()).await?;
    owner.offer().await?.recv::<NotifyOwner>().await?;
    resource.send::<Shared>(&()).await?;
    peer.recv::<Shared>().await?;
    worker.send::<NotifyPeer>(&()).await?;
    peer.recv::<NotifyPeer>().await?;
    peer.send::<Shared>(&()).await?;
    resource.recv::<Shared>().await?;
    worker.send::<Loan>(resource).await?;
    let _returned = owner.recv::<Loan>().await?;
    assert!(network.queue_is_empty());
    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn an_ambiguous_route_arm_does_not_reject_an_unambiguous_resolved_send()
-> core::result::Result<(), hibana::EndpointError> {
    use crate::runtime::resolver::DecisionArm;
    use core::cell::Cell;

    type Shared = g::Msg<0, ()>;
    type LeftNotice = g::Msg<1, ()>;
    type LeftNext = g::Msg<2, ()>;
    type ANotice = g::Msg<4, ()>;
    type AAck = g::Msg<5, ()>;
    type AReturn = g::Msg<6, ()>;
    type BNotice = g::Msg<8, ()>;
    type BAck = g::Msg<9, ()>;
    type BReturn = g::Msg<10, ()>;
    let global = g::route(
        g::seq(
            g::send::<0, 1, Shared>(),
            g::seq(g::send::<0, 2, LeftNotice>(), g::send::<1, 2, LeftNext>()),
        ),
        g::par(
            g::seq(
                g::send::<0, 1, Shared>(),
                g::seq(
                    g::send::<1, 2, ANotice>(),
                    g::seq(g::send::<2, 1, AAck>(), g::send::<1, 0, AReturn>()),
                ),
            ),
            g::seq(
                g::send::<0, 1, Shared>(),
                g::seq(
                    g::send::<1, 2, BNotice>(),
                    g::seq(g::send::<2, 1, BAck>(), g::send::<1, 0, BReturn>()),
                ),
            ),
        ),
    )
    .resolve::<17>();
    let sender_program = project::<0>(&global);
    let receiver_program = project::<1>(&global);
    let service_program = project::<2>(&global);
    let network = TestTransport::new();
    let mut slab = [0; 32 * 1024];
    let decision = (Cell::new(DecisionArm::Right), Cell::new(0));
    let mut storage = SessionKitStorage::uninit();
    let runtime = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    runtime
        .set_resolver(
            &sender_program,
            ResolverRef::<17>::decision_state(&decision, |(arm, calls)| {
                calls.set(calls.get() + 1);
                Ok(arm.get())
            }),
        )
        .unwrap();
    let session = SessionId::new(1703);
    let mut sender = runtime.enter(session, &sender_program).unwrap();
    let mut receiver = runtime.enter(session, &receiver_program).unwrap();
    let mut service = runtime.enter(session, &service_program).unwrap();
    let mut tap = runtime.tap();
    tap.by_ref().for_each(drop);

    let error = (sender.send::<Shared>(&()))
        .await
        .expect_err("the whole endpoint cannot choose a parallel lane");
    assert!(error.is_unavailable(), "{error:?}");
    assert_eq!(decision.1.get(), 1);
    assert!(network.queue_is_empty());
    let audit = tap.next().expect("the selected arm must be audited");
    assert_eq!(audit.id(), crate::runtime::tap::RESOLVER_AUDIT);
    assert_eq!(audit.arg0(), session.raw());
    assert_eq!(audit.arg1(), 17);
    assert_eq!(audit.causal_key(), 1);
    assert!(tap.next().is_none());

    decision.0.set(DecisionArm::Left);
    sender.send::<Shared>(&()).await?;
    assert_eq!(decision.1.get(), 2);
    receiver.offer().await?.recv::<Shared>().await?;
    sender.send::<LeftNotice>(&()).await?;
    service.offer().await?.recv::<LeftNotice>().await?;
    receiver.send::<LeftNext>(&()).await?;
    service.recv::<LeftNext>().await?;
    assert!(network.queue_is_empty());
    Ok(())
}
