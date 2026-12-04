use super::*;
use crate::{
    test_support::transport::{TestRx, TestTx},
    transport::{Outgoing, PortOpen, ReceivedFrame, Transport, TransportError},
};
use core::{
    cell::{Cell, RefCell},
    ptr::NonNull,
    task::{Context, Poll},
};
use std::{boxed::Box, rc::Rc};

type DropAction = (NonNull<()>, unsafe fn(NonNull<()>));

/// One external I/O callback. Its erased pointer is used only while the test
/// keeps the stationary target alive, and is removed before invoking Drop.
struct DropHook(Cell<Option<DropAction>>);

impl DropHook {
    fn arm<T>(&self, target: &RefCell<Option<T>>) {
        unsafe fn drop_target<T>(ptr: NonNull<()>) {
            // SAFETY: arm pairs this pointer with its exact live RefCell type.
            let target = unsafe { ptr.cast::<RefCell<Option<T>>>().as_ref() };
            let value = target.borrow_mut().take();
            drop(value);
        }
        assert!(self.0.get().is_none());
        self.0
            .set(Some((NonNull::from(target).cast(), drop_target::<T>)));
    }

    fn fire(&self) {
        if let Some((ptr, callback)) = self.0.take() {
            // SAFETY: the target stays live until this one-shot callback fires.
            unsafe { callback(ptr) };
        }
    }
}

struct DropOnSend {
    inner: TestTransport,
    hook: Rc<DropHook>,
}

impl Transport for DropOnSend {
    type Tx<'a>
        = TestTx
    where
        Self: 'a;
    type Rx<'a>
        = TestRx<'a>
    where
        Self: 'a;

    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        self.inner.open(port)
    }

    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        out: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.hook.fire();
        self.inner.poll_send(tx, out, cx)
    }

    fn cancel_send(&self, tx: &mut Self::Tx<'_>) {
        self.inner.cancel_send(tx);
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Self::Rx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        self.inner.poll_recv(rx, cx)
    }

    fn requeue<'a>(&self, rx: &mut Self::Rx<'a>) -> Result<(), TransportError> {
        self.inner.requeue(rx)
    }
}

struct AfterAcceptance<'a> {
    inner: TestTransport,
    hook: &'a DropHook,
    report_error: bool,
    cancellations: &'a Cell<usize>,
}

impl Transport for AfterAcceptance<'_> {
    type Tx<'a>
        = TestTx
    where
        Self: 'a;
    type Rx<'a>
        = TestRx<'a>
    where
        Self: 'a;

    fn initial_endpoint_binding(
        &self,
        session: SessionId,
        role: u8,
    ) -> Option<&crate::transport::EndpointBinding> {
        self.inner.initial_endpoint_binding(session, role)
    }

    fn open(&self, port: PortOpen) -> (TestTx, TestRx<'_>) {
        self.inner.open(port)
    }

    fn poll_send(
        &self,
        tx: &mut TestTx,
        outgoing: Outgoing<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        core::task::ready!(self.inner.poll_send(tx, outgoing, cx))?;
        self.hook.fire();
        if self.report_error {
            return Poll::Ready(Err(TransportError::Failed));
        }
        Poll::Ready(Ok(()))
    }

    fn cancel_send(&self, tx: &mut TestTx) {
        self.cancellations.set(self.cancellations.get() + 1);
        self.inner.cancel_send(tx);
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut TestRx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        self.inner.poll_recv(rx, cx)
    }

    fn requeue(&self, rx: &mut TestRx<'_>) -> Result<(), TransportError> {
        self.inner.requeue(rx)
    }
}

#[test]
fn accepted_owned_send_retires_once_after_success_or_local_failure() {
    use crate::{
        endpoint::proof_snapshot::view_tag,
        rendezvous::SessionFaultKind::{EndpointDropped, TransportClosed},
    };
    use core::{future::Future, task::Waker};

    type Loan<'r> = g::Msg<1, crate::Endpoint<'r, 10>>;
    type Read = g::Msg<2, u32>;
    type Side = g::Msg<3, ()>;
    let global = g::par(
        g::seq(g::send::<0, 1, Loan>(), g::send::<10, 1, Read>()),
        g::send::<2, 3, Side>(),
    );
    let (owner, worker, resource, side) = (
        project::<0>(&global),
        project::<1>(&global),
        project::<10>(&global),
        project::<2>(&global),
    );
    for fault in [None, Some(EndpointDropped), Some(TransportClosed)] {
        let sid = SessionId::new(9871);
        let network = TestTransport::new();
        let hook = DropHook(Cell::new(None));
        let cancellations = Cell::new(0);
        let mut origin_slab = [0; 32 * 1024];
        let mut peer_slab = [0; 32 * 1024];
        let mut origin_storage = SessionKitStorage::uninit();
        let mut peer_storage = SessionKitStorage::uninit();
        let origin = origin_storage
            .init()
            .rendezvous(
                &mut origin_slab,
                AfterAcceptance {
                    inner: network.clone(),
                    hook: &hook,
                    report_error: fault == Some(TransportClosed),
                    cancellations: &cancellations,
                },
            )
            .unwrap();
        let peer = peer_storage
            .init()
            .rendezvous(&mut peer_slab, network.clone())
            .unwrap();
        let mut sender = origin.enter(sid, &owner).unwrap();
        let resource = origin.enter(sid, &resource).unwrap();
        let side = RefCell::new(Some(origin.enter(sid, &side).unwrap()));
        let mut receiver = peer.enter(sid, &worker).unwrap();
        let owner_tag = view_tag(&sender);
        let resource_tag = view_tag(&resource);
        let mut send = Box::pin(sender.send::<Loan>(resource));
        let mut cx = Context::from_waker(Waker::noop());
        network.pause_send(0);
        assert!(send.as_mut().poll(&mut cx).is_pending());
        assert!(network.queue_is_empty());
        // SAFETY: sender retains the actor allocation for both observed tags.
        assert!(unsafe { resource_tag.matches_header() });

        if fault == Some(EndpointDropped) {
            hook.arm(&side);
        }
        network.resume_send();
        let Poll::Ready(sent) = send.as_mut().poll(&mut cx) else {
            panic!("the transport finished the parked send");
        };
        assert_eq!(sent.is_ok(), fault.is_none());
        if let Err(error) = sent {
            assert!(!error.is_unavailable());
        }
        assert_eq!(side.borrow().is_none(), fault == Some(EndpointDropped));
        // SAFETY: the original sender is still live and the calls have released
        // their operation leases. Its erased transport is AfterAcceptance.
        let cut = unsafe { owner_tag.actor_call_cut::<AfterAcceptance<'_>>() };
        assert_eq!(cut.fault, fault);
        // SAFETY: as above, including when the resource tag is already stale.
        assert_eq!(unsafe { resource_tag.matches_header() }, fault.is_some());
        assert_eq!(cancellations.get(), 0);

        let mut received = Box::pin(receiver.recv::<Loan>());
        let Poll::Ready(Ok(mut moved)) = received.as_mut().poll(&mut cx) else {
            panic!("the independent runtime must receive the accepted Endpoint");
        };
        drop(received);
        assert!(matches!(
            Box::pin(moved.send::<Read>(&42)).as_mut().poll(&mut cx),
            Poll::Ready(Ok(()))
        ));
        assert!(matches!(
            Box::pin(receiver.recv::<Read>()).as_mut().poll(&mut cx),
            Poll::Ready(Ok(42))
        ));
        drop(send);
        // SAFETY: sender still retains the original pinned allocation.
        assert!(!unsafe { resource_tag.matches_header() });
        // SAFETY: sender's matching tag and concrete transport remain valid.
        assert_eq!(
            unsafe { owner_tag.snapshot::<AfterAcceptance<'_>>() }.live_views,
            1
        );
        assert_eq!(cancellations.get(), 0);
    }
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_reentrant_arm_drop_cancels_and_wakes_its_pending_sibling()
-> core::result::Result<(), hibana::EndpointError> {
    type Left = g::Msg<131, u32>;
    type Right = g::Msg<132, u32>;
    let global = g::par(g::send::<0, 1, Left>(), g::send::<0, 1, Right>());
    let program = project::<0>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let mut endpoint = rv.enter(SessionId::new(1653), &program).unwrap();
    let [mut left, right] = endpoint.par().unwrap();
    let target = RefCell::new(Some(right));
    hook.arm(&target);
    network.pause_send(0);
    {
        let sent = crate::test_support::in_process::timeout(
            core::time::Duration::from_secs(10),
            left.send::<Left>(&7),
        )
        .await;
        assert!(
            sent.is_ok(),
            "a drop inside poll_send must not lose cancellation or its wakeup"
        );
        assert!(
            sent.unwrap().is_err(),
            "the incomplete sibling ended the run"
        );
    };
    assert!(target.borrow().is_none());
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_reentrant_completed_arm_drop_preserves_its_pending_sibling()
-> core::result::Result<(), hibana::EndpointError> {
    type Request = g::Msg<133, u32>;
    type Notice = g::Msg<134, u32>;
    let global = g::par(g::send::<0, 1, Request>(), g::send::<0, 1, Notice>());
    let client_program = project::<0>(&global);
    let server_program = project::<1>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1655);
    let mut client = rv.enter(sid, &client_program).unwrap();
    let mut server = rv.enter(sid, &server_program).unwrap();
    let [mut request, mut notice] = client.par().unwrap();
    {
        notice.send::<Notice>(&9).await.unwrap();
        assert_eq!(server.recv::<Notice>().await.unwrap(), 9);
        let target = RefCell::new(Some(notice));
        hook.arm(&target);
        network.pause_send(0);
        (async {
            let (sent, ()) = async {
                async { Ok::<_, hibana::EndpointError>((request.send::<Request>(&7)).await) };
                async {
                    let _: () = (async {
                        crate::test_support::in_process::sleep(core::time::Duration::from_secs(1))
                            .await;
                        network.resume_send();
                    })
                    .await;
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await
            .expect("all child results are data");
            sent.expect("dropping a completed arm must not cancel another arm");
            assert_eq!(server.recv::<Request>().await.unwrap(), 7);
        })
        .await;
        assert!(target.borrow().is_none());
    };
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn multiple_reentrant_arm_drops_are_all_drained()
-> core::result::Result<(), hibana::EndpointError> {
    type Request = g::Msg<135, u32>;
    type First = g::Msg<136, u32>;
    type Second = g::Msg<137, u32>;
    let global = g::par(
        g::send::<0, 1, Request>(),
        g::par(g::send::<0, 1, First>(), g::send::<0, 1, Second>()),
    );
    let program = project::<0>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let mut client = rv.enter(SessionId::new(1656), &program).unwrap();
    let [mut request, first, second] = client.par().unwrap();
    let target = RefCell::new(Some((first, second)));
    hook.arm(&target);
    network.pause_send(0);
    {
        let sent = (request.send::<Request>(&7)).await;
        assert!(sent.is_err(), "the incomplete siblings ended the run");
    };
    assert!(target.borrow().is_none());
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}
#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_reentrant_future_drop_releases_its_operation_before_reuse()
-> core::result::Result<(), hibana::EndpointError> {
    use core::{future::Future, task::Poll};
    type Request = g::Msg<138, u32>;
    type Notice = g::Msg<139, u32>;
    let global = g::par(g::send::<0, 1, Request>(), g::send::<0, 1, Notice>());
    let client_program = project::<0>(&global);
    let server_program = project::<1>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1657);
    let mut client = rv.enter(sid, &client_program).unwrap();
    let mut server = rv.enter(sid, &server_program).unwrap();
    let [mut request, mut notice] = client.par().unwrap();
    {
        network.pause_send(0);
        let mut pending = Box::pin(notice.send::<Notice>(&3));
        core::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let target = RefCell::new(Some(pending));
        hook.arm(&target);
        (async {
            let (sent, ()) = async {
                async { Ok::<_, hibana::EndpointError>((request.send::<Request>(&7)).await) };
                async {
                    let _: () = (async {
                        crate::test_support::in_process::sleep(core::time::Duration::from_secs(1))
                            .await;
                        network.resume_send();
                    })
                    .await;
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await
            .expect("all child results are data");
            sent.unwrap();
            assert_eq!(server.recv::<Request>().await.unwrap(), 7);
        })
        .await;
        assert!(target.borrow().is_none());
        drop(target);
        notice
            .send::<Notice>(&9)
            .await
            .expect("dropping its future must release the operation");
        assert_eq!(server.recv::<Notice>().await.unwrap(), 9);
    };
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_reentrant_receive_drop_allows_the_same_step_to_be_received()
-> core::result::Result<(), hibana::EndpointError> {
    use core::future::Future;
    type Request = g::Msg<140, u32>;
    type Notice = g::Msg<141, u32>;
    let global = g::par(g::send::<0, 1, Request>(), g::send::<1, 0, Notice>());
    let client_program = project::<0>(&global);
    let server_program = project::<1>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1659);
    let mut client = rv.enter(sid, &client_program).unwrap();
    let mut server = rv.enter(sid, &server_program).unwrap();
    let [mut request, mut notice] = client.par().unwrap();
    {
        (async {
            let mut pending = Box::pin(notice.recv::<Notice>());
            core::future::poll_fn(|cx| {
                assert!(pending.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            let target = RefCell::new(Some(pending));
            hook.arm(&target);
            request.send::<Request>(&7).await.unwrap();
            assert!(target.borrow().is_none());
            drop(target);
            assert_eq!(server.recv::<Request>().await.unwrap(), 7);
            server.send::<Notice>(&9).await.unwrap();
            assert_eq!(notice.recv::<Notice>().await.unwrap(), 9);
        })
        .await;
    };
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_reentrant_branch_drop_preserves_its_selected_frame()
-> core::result::Result<(), hibana::EndpointError> {
    type Request = g::Msg<142, u32>;
    type Notice = g::Msg<143, u32>;
    type Other = g::Msg<144, u32>;
    let global = g::par(
        g::send::<0, 1, Request>(),
        g::route(g::send::<1, 0, Notice>(), g::send::<1, 0, Other>()),
    );
    let client_program = project::<0>(&global);
    let server_program = project::<1>(&global);
    let network = TestTransport::new();
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1660);
    let mut client = rv.enter(sid, &client_program).unwrap();
    let mut server = rv.enter(sid, &server_program).unwrap();
    let [mut request, mut notice] = client.par().unwrap();
    {
        (async {
            server.send::<Notice>(&9).await.unwrap();
            let branch = notice.offer().await.unwrap();
            assert_eq!(branch.label(), 143);
            let target = RefCell::new(Some(branch));
            hook.arm(&target);
            request.send::<Request>(&7).await.unwrap();
            assert!(target.borrow().is_none());
            drop(target);
            let branch = notice
                .offer()
                .await
                .expect("the selected branch must be restored");
            assert_eq!(branch.label(), 143);
            assert_eq!(branch.recv::<Notice>().await.unwrap(), 9);
            assert_eq!(server.recv::<Request>().await.unwrap(), 7);
        })
        .await;
    };
    assert!(hook.0.get().is_none());
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn a_wire_validator_cannot_restart_a_roll_after_dropping_its_entry_view()
-> core::result::Result<(), hibana::EndpointError> {
    use crate::transport::wire::{CodecError, Payload, ReceivedPayload, WireEncode, WirePayload};

    std::thread_local! { static RETIRE: DropHook = const { DropHook(Cell::new(None)) }; }
    struct Request;
    impl WireEncode for Request {
        fn encode_into(&self, out: &mut [u8]) -> Result<usize, CodecError> {
            ().encode_into(out)
        }
    }
    impl WirePayload for Request {
        const SCHEMA_ID: u32 = <() as WirePayload>::SCHEMA_ID;
        type Decoded<'a> = ();

        fn validate_payload(input: Payload<'_>) -> Result<(), CodecError> {
            <() as WirePayload>::validate_payload(input)?;
            RETIRE.with(DropHook::fire);
            Ok(())
        }

        fn decode_validated_payload(_input: ReceivedPayload<'_, Self>) {}
    }

    type Loan = g::Msg<144, crate::Endpoint<'static, 2>>;
    type Start = g::Msg<145, Request>;
    type Ack = g::Msg<146, ()>;
    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(g::send::<0, 1, Start>(), g::send::<2, 0, Ack>()).roll(),
    );
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, TestTransport::new())
        .unwrap();
    let sid = SessionId::new(1965);
    let mut sender = rv.enter(sid, &project::<0>(&global)).unwrap();
    let mut receiver = rv.enter(sid, &project::<1>(&global)).unwrap();
    let resource = rv.enter(sid, &project::<2>(&global)).unwrap();
    sender.send::<Loan>(resource).await?;
    let mut resource = receiver.recv::<Loan>().await?;
    sender.send::<Start>(&Request).await?;
    receiver.recv::<Start>().await?;
    resource.send::<Ack>(&()).await?;
    sender.recv::<Ack>().await?;
    sender.send::<Start>(&Request).await?;

    let target = RefCell::new(Some(resource));
    let commits = || {
        rv.tap()
            .filter(|event| event.id() == crate::observe::ids::ENDPOINT_RECV)
            .count()
    };
    let before = commits();
    RETIRE.with(|hook| hook.arm(&target));
    let result = receiver.recv::<Start>().await;
    assert!(
        target.borrow().is_none(),
        "the wire validator retired the completed view"
    );
    assert!(
        matches!(result, Err(error) if !error.is_unavailable()),
        "an accepted frame cannot be retried"
    );
    assert_eq!(commits(), before, "the next visit never committed");
    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn cancelling_offer_task_on_a_completed_arm_during_sibling_send_keeps_session_live()
-> core::result::Result<(), hibana::EndpointError> {
    use core::future::{Future, pending};

    type First = g::Msg<147, u32>;
    type Second = g::Msg<148, u32>;
    let global = g::par(g::send::<0, 1, First>(), g::send::<0, 1, Second>());
    let hook = Rc::new(DropHook(Cell::new(None)));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: TestTransport::new(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1967);
    let mut sender = rv.enter(sid, &project::<0>(&global)).unwrap();
    let mut receiver = rv.enter(sid, &project::<1>(&global)).unwrap();
    let [mut first, mut second] = sender.par().unwrap();

    second.send::<Second>(&2).await?;
    assert_eq!(receiver.recv::<Second>().await?, 2);
    let mut task = Box::pin(async move {
        let offer = second.offer();
        pending::<()>().await;
        drop(offer);
    });
    core::future::poll_fn(|cx| {
        assert!(task.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    let target = RefCell::new(Some(task));
    hook.arm(&target);
    first.send::<First>(&1).await?;
    assert!(target.borrow().is_none());
    assert_eq!(receiver.recv::<First>().await?, 1);
    Ok(())
}

#[hibana_runtime::main(crate::test_support::in_process::InProcess::default())]
#[test]
async fn cancelling_offer_task_with_a_preview_requeues_before_faulting_its_unfinished_arm()
-> core::result::Result<(), hibana::EndpointError> {
    use core::future::{Future, pending};

    type Out = g::Msg<149, u32>;
    type Reply = g::Msg<150, u32>;
    let global = g::par(g::send::<0, 1, Out>(), g::send::<1, 0, Reply>());
    let hook = Rc::new(DropHook(Cell::new(None)));
    let network = TestTransport::new();
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            DropOnSend {
                inner: network.clone(),
                hook: hook.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(1968);
    let mut client = rv.enter(sid, &project::<0>(&global)).unwrap();
    let mut server = rv.enter(sid, &project::<1>(&global)).unwrap();
    let [mut outbound, mut inbound] = client.par().unwrap();
    server.send::<Reply>(&42).await?;
    let (header, payload) = network.queued_frame(0);
    let mut task = Box::pin(async move {
        let preview = inbound.offer().await.unwrap();
        assert_eq!(preview.label(), 150);
        pending::<()>().await;
        drop(preview);
    });
    core::future::poll_fn(|cx| {
        assert!(task.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
    assert!(
        network.queue_is_empty(),
        "the ordinary preview holds the frame"
    );
    let target = RefCell::new(Some(task));
    hook.arm(&target);
    assert!(
        outbound.send::<Out>(&1).await.is_err(),
        "the unfinished fragment still faults"
    );
    assert!(target.borrow().is_none());
    let (restored_header, restored_payload) = network.queued_frame(0);
    assert_eq!(restored_header.bytes(), header.bytes());
    assert_eq!(restored_payload, payload);
    Ok(())
}
