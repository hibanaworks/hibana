//! Parallel borrows retain their repeat origin across nested scopes and pending I/O.
mod common;
#[path = "../examples/support/in_process.rs"]
pub mod in_process;
use hibana::{
    g,
    runtime::{SessionKitStorage, ids::SessionId, program::project},
};

type Prefix = g::Msg<231, ()>;
type Work = g::Msg<232, ()>;
type Ack = g::Msg<233, ()>;
type Tick = g::Msg<234, ()>;

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_pending_loan_return_leaves_the_workers_parallel_prefix_borrowable()
-> Result<(), hibana::EndpointError> {
    use hibana::{
        Endpoint,
        runtime::resolver::{DecisionArm, ResolverRef},
    };
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type Left = g::Msg<1, ()>;
    type Right = g::Msg<2, ()>;
    type Notice = g::Msg<3, ()>;
    type Independent = g::Msg<4, ()>;
    type Returned<'r> = g::Msg<5, Endpoint<'r, 3>>;
    let choice = g::route(
        g::send::<3, 2, Left>(),
        g::seq(g::send::<3, 2, Right>(), g::send::<1, 2, Notice>()),
    )
    .resolve::<0>();
    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::par(choice, g::send::<3, 2, Independent>()),
            g::send::<1, 0, Returned>(),
        ),
    );
    let owner_program = project::<0>(&global);
    let worker_program = project::<1>(&global);
    let peer_program = project::<2>(&global);
    let resource_program = project::<3>(&global);
    for arm in [DecisionArm::Left, DecisionArm::Right] {
        let network = common::TestTransport::new();
        let [mut a, mut b, mut c] = [[0; 16384]; 3];
        let [mut sa, mut sb, mut sc] = core::array::from_fn(|_| SessionKitStorage::uninit());
        let initial = sa.init().rendezvous(&mut a, network.clone()).unwrap();
        let holder = sb.init().rendezvous(&mut b, network.clone()).unwrap();
        let service = sc.init().rendezvous(&mut c, network).unwrap();
        holder
            .set_resolver(
                &resource_program,
                ResolverRef::<0>::decision_state(&arm, |a| Ok(*a)),
            )
            .unwrap();
        let sid = SessionId::new(12960);
        let mut owner = initial.enter(sid, &owner_program).unwrap();
        let resource = initial.enter(sid, &resource_program).unwrap();
        let mut worker = holder.enter(sid, &worker_program).unwrap();
        let mut peer = service.enter(sid, &peer_program).unwrap();
        owner.send::<Loan>(resource).await?;
        let mut resource = worker.recv::<Loan>().await?;
        {
            // Notice depends on a choice made through the delegated view.
            let [mut notice] = worker.par()?;
            let [mut decision, mut independent] = resource.par()?;
            independent.send::<Independent>(&()).await?;
            peer.recv::<Independent>().await?;
            match arm {
                DecisionArm::Left => {
                    decision.send::<Left>(&()).await?;
                    peer.recv::<Left>().await?;
                }
                DecisionArm::Right => {
                    decision.send::<Right>(&()).await?;
                    peer.recv::<Right>().await?;
                    notice.send::<Notice>(&()).await?;
                    peer.recv::<Notice>().await?;
                }
            }
        }
        worker.send::<Returned>(resource).await?;
        let _resource = owner.recv::<Returned>().await?;
    }
    Ok(())
}

#[path = "common/admission_observations.rs"]
mod admission_observations;
use admission_observations::{observed_poll, record_contracts, record_observation};

fn record_visit_polls(direction: &str, arms: [u8; 2], polls: [&str; 3], histories: [String; 4]) {
    record_observation(&format!(
        "{direction} {} {} {} {} {} | {}",
        arms[0],
        arms[1],
        polls[0],
        polls[1],
        polls[2],
        histories.join(" | ")
    ));
}

/// The fixture's carrier accepts and publishes each successful send in the same
/// poll. Read the physical queue before delivery, and check those witnesses
/// against both actors' synchronous commit observations at each measured cut.
#[derive(Default)]
struct VisitCapture {
    taps: std::cell::RefCell<Vec<(usize, hibana::runtime::tap::TapEvent)>>,
    accepted: std::cell::RefCell<Vec<(u64, [u8; 9])>>,
}

impl VisitCapture {
    fn accepted(&self, net: &common::TestTransport, receiver: u8) {
        let frame = net.newest_accepted_frame(receiver);
        let header = frame.header.bytes();
        assert_eq!(header[6], receiver);
        self.accepted.borrow_mut().push((frame.witness, header));
    }

    fn history(&self, session: SessionId, checkpoints: [Option<u32>; 2]) -> String {
        use hibana::runtime::tap;
        let mut counts = [0; 2];
        let frames = self.accepted.borrow();
        let mut sent = 0;
        let mut points = Vec::new();
        for &(producer, event) in self.taps.borrow().iter() {
            assert_eq!(
                event.ts(),
                counts[producer],
                "missing or reordered producer record"
            );
            counts[producer] += 1;
            let side = match event.id() {
                tap::ENDPOINT_SEND => "s",
                tap::ENDPOINT_RECV => "r",
                tap::ENDPOINT_SESSION => panic!("unexpected session operation"),
                _ => continue,
            };
            let actor = event.causal_key() >> 8;
            let [view, lane, high, low] = event.arg1().to_be_bytes();
            let origin = u16::from_be_bytes([high, low]);
            assert_eq!(usize::from(actor), producer);
            assert_eq!(event.causal_key() as u8, if side == "s" { 1 } else { 2 });
            assert_eq!(event.arg0(), session.raw());
            if event.id() == tap::ENDPOINT_SEND {
                let (witness, header) = frames[sent];
                assert_eq!(witness, sent as u64);
                assert_eq!(header[..4], session.raw().to_be_bytes());
                assert_eq!(
                    (header[4], header[5], header[7], header[8]),
                    (lane, view, high, low)
                );
                points.push(format!("a{actor}/{view}/{origin}>{}", header[6]));
                sent += 1;
            }
            points.push(format!("{side}{actor}/{view}/{origin}"));
        }
        assert_eq!(sent, frames.len(), "physical send missing its publication");
        assert_eq!(checkpoints, counts.map(Some), "incomplete capture");
        points.join(",")
    }
}

#[derive(Default)]
struct VisitWake(std::sync::atomic::AtomicBool);

impl std::task::Wake for VisitWake {
    fn wake(self: std::sync::Arc<Self>) {
        self.wake_by_ref()
    }
    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn alternate_visit_send_waits_for_the_other_delegated_views_receipt()
-> Result<(), hibana::EndpointError> {
    use core::{future::poll_fn, pin::pin, task::Poll};
    use hibana::Endpoint;

    const SERVICE: u8 = 0;
    const HOLDER: u8 = 1;
    const GAUGE: u8 = 2;
    const FILE: u8 = 3;
    type Loan<'r, const R: u8> = g::Msg<R, Endpoint<'r, R>>;
    type First = g::Msg<10, u8>;
    type Second = g::Msg<11, u8>;
    type Reading = g::Msg<12, u8>;
    let measure = g::seq(
        g::route(
            g::send::<GAUGE, SERVICE, First>(),
            g::send::<GAUGE, SERVICE, Second>(),
        ),
        g::seq(
            g::send::<SERVICE, GAUGE, Reading>(),
            g::send::<GAUGE, FILE, Reading>(),
        ),
    );
    let global = g::seq(
        g::send::<SERVICE, HOLDER, Loan<GAUGE>>(),
        g::seq(g::send::<SERVICE, HOLDER, Loan<FILE>>(), measure.roll()),
    );
    let service_program = project::<SERVICE>(&global);
    let holder_program = project::<HOLDER>(&global);
    let gauge_program = project::<GAUGE>(&global);
    let file_program = project::<FILE>(&global);

    record_contracts("send", &holder_program);
    for (first, next_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let net = common::TestTransport::new();
        let mut service_slab = [0; 32 * 1024];
        let mut holder_slab = [0; 32 * 1024];
        let capture = VisitCapture::default();
        let observe_service = |event| capture.taps.borrow_mut().push((0, event));
        let observe_holder = |event| capture.taps.borrow_mut().push((1, event));
        let mut service_storage = SessionKitStorage::uninit();
        let mut holder_storage = SessionKitStorage::uninit();
        let owner = service_storage
            .init()
            .rendezvous(&mut service_slab, net.clone())
            .unwrap();
        let guest = holder_storage
            .init()
            .rendezvous(&mut holder_slab, net.clone())
            .unwrap();
        owner.observe(&observe_service);
        guest.observe(&observe_holder);
        let session = SessionId::new(11);
        let history = || {
            capture.history(
                session,
                [owner.tap().checkpoint(), guest.tap().checkpoint()],
            )
        };
        let mut service = owner.enter(session, &service_program).unwrap();
        let mut holder = guest.enter(session, &holder_program).unwrap();
        service
            .send::<Loan<GAUGE>>(owner.enter(session, &gauge_program).unwrap())
            .await?;
        capture.accepted(&net, HOLDER);
        let mut gauge = holder.recv::<Loan<GAUGE>>().await?;
        service
            .send::<Loan<FILE>>(owner.enter(session, &file_program).unwrap())
            .await?;
        capture.accepted(&net, HOLDER);
        let mut file = holder.recv::<Loan<FILE>>().await?;

        let request = if first {
            gauge.send::<First>(&1).await?;
            capture.accepted(&net, SERVICE);
            service.recv::<First>().await?
        } else {
            gauge.send::<Second>(&1).await?;
            capture.accepted(&net, SERVICE);
            service.recv::<Second>().await?
        };
        service.send::<Reading>(&request).await?;
        capture.accepted(&net, GAUGE);
        let before_own = history();
        // The gauge still owes its own receive. It cannot wait on itself.
        let own_receipt = {
            let mut premature = pin!(async {
                if next_first {
                    gauge.send::<First>(&2).await
                } else {
                    gauge.send::<Second>(&2).await
                }
            });
            let poll = poll_fn(|cx| Poll::Ready(premature.as_mut().poll(cx))).await;
            assert!(matches!(&poll, Poll::Ready(Err(e)) if e.is_unavailable()));
            observed_poll(&poll)
        };
        assert_eq!(history(), before_own);
        let reading = gauge.recv::<Reading>().await?;
        gauge.send::<Reading>(&reading).await?;
        capture.accepted(&net, FILE);
        let before_wait = history();
        net.pause_send(GAUGE);
        let mut next = pin!(async {
            if next_first {
                gauge.send::<First>(&2).await
            } else {
                gauge.send::<Second>(&2).await
            }
        });
        let woke = std::sync::Arc::new(VisitWake::default());
        let waker = woke.clone().into();
        let waiting = next
            .as_mut()
            .poll(&mut core::task::Context::from_waker(&waker));
        assert!(waiting.is_pending());
        assert!(!net.paused_send_is_waiting(GAUGE));
        assert_eq!(history(), before_wait);
        assert_eq!(file.recv::<Reading>().await?, 1);
        assert!(
            woke.0.load(std::sync::atomic::Ordering::Relaxed),
            "file receipt must wake the parked send"
        );
        assert!(net.queue_is_empty());
        let before_ready = history();
        // The same future can now reach transport. A full carrier must not
        // turn protocol permission into rejection or publish a frame early.
        let blocked = next
            .as_mut()
            .poll(&mut core::task::Context::from_waker(&waker));
        assert!(blocked.is_pending());
        assert!(net.paused_send_is_waiting(GAUGE));
        assert!(net.queue_is_empty());
        assert_eq!(history(), before_ready);
        woke.0.store(false, std::sync::atomic::Ordering::Relaxed);
        net.resume_send();
        assert!(woke.0.load(std::sync::atomic::Ordering::Relaxed));
        let completed = poll_fn(|cx| Poll::Ready(next.as_mut().poll(cx))).await;
        assert!(matches!(completed, Poll::Ready(Ok(()))));
        capture.accepted(&net, SERVICE);
        record_visit_polls(
            "send",
            [
                if first { 10 } else { 11 },
                if next_first { 10 } else { 11 },
            ],
            [
                own_receipt,
                observed_poll(&waiting),
                observed_poll(&completed),
            ],
            [before_own, before_wait, before_ready, history()],
        );
        let Poll::Ready(result) = completed else {
            panic!("second visit did not send after the receipt")
        };
        result?;
        let second = if next_first {
            service.recv::<First>().await?
        } else {
            service.recv::<Second>().await?
        };
        assert_eq!(second, 2);
        assert!(net.queue_is_empty());
    }
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn alternate_visit_grant_waits_while_another_view_holds_the_tool()
-> Result<(), hibana::EndpointError> {
    use core::{future::poll_fn, pin::pin, task::Poll};
    use hibana::Endpoint;
    const CABINET: u8 = 0;
    const HOLDER: u8 = 1;
    const A: u8 = 2;
    const B: u8 = 3;
    const TOOL: u8 = 4;
    type Loan<'r, const V: u8> = g::Msg<V, Endpoint<'r, V>>;
    type Alpha<'r> = g::Msg<10, Endpoint<'r, TOOL>>;
    type Beta<'r> = g::Msg<11, Endpoint<'r, TOOL>>;
    type Returned<'r> = g::Msg<12, Endpoint<'r, TOOL>>;
    type Use = g::Msg<13, u8>;
    let alpha = g::seq(
        g::send::<CABINET, A, Alpha>(),
        g::seq(g::send::<TOOL, A, Use>(), g::send::<A, CABINET, Returned>()),
    );
    let beta = g::seq(
        g::send::<CABINET, B, Beta>(),
        g::seq(g::send::<TOOL, B, Use>(), g::send::<B, CABINET, Returned>()),
    );
    let global = g::seq(
        g::send::<CABINET, HOLDER, Loan<A>>(),
        g::seq(
            g::send::<CABINET, HOLDER, Loan<B>>(),
            g::route(alpha, beta).roll(),
        ),
    );
    let cabinet_program = project::<CABINET>(&global);
    let holder_program = project::<HOLDER>(&global);
    let a_program = project::<A>(&global);
    let b_program = project::<B>(&global);
    let tool_program = project::<TOOL>(&global);
    let net = common::TestTransport::new();
    record_contracts("recv", &holder_program);
    let mut cabinet_slab = [0; 32 * 1024];
    let mut holder_slab = [0; 32 * 1024];
    let capture = VisitCapture::default();
    let observe_cabinet = |event| capture.taps.borrow_mut().push((0, event));
    let observe_holder = |event| capture.taps.borrow_mut().push((1, event));
    let mut cs = SessionKitStorage::uninit();
    let mut hs = SessionKitStorage::uninit();
    let issuer = cs
        .init()
        .rendezvous(&mut cabinet_slab, net.clone())
        .unwrap();
    let receiver = hs.init().rendezvous(&mut holder_slab, net.clone()).unwrap();
    issuer.observe(&observe_cabinet);
    receiver.observe(&observe_holder);
    let session = SessionId::new(112);
    let history = || {
        capture.history(
            session,
            [issuer.tap().checkpoint(), receiver.tap().checkpoint()],
        )
    };
    let mut cabinet = issuer.enter(session, &cabinet_program).unwrap();
    let mut holder = receiver.enter(session, &holder_program).unwrap();
    cabinet
        .send::<Loan<A>>(issuer.enter(session, &a_program).unwrap())
        .await?;
    capture.accepted(&net, HOLDER);
    let mut a = holder.recv::<Loan<A>>().await?;
    cabinet
        .send::<Loan<B>>(issuer.enter(session, &b_program).unwrap())
        .await?;
    capture.accepted(&net, HOLDER);
    let mut b = holder.recv::<Loan<B>>().await?;
    cabinet
        .send::<Alpha>(issuer.enter(session, &tool_program).unwrap())
        .await?;
    capture.accepted(&net, A);
    let mut tool = a.recv::<Alpha>().await?;

    let mut tool = {
        let mut grant = pin!(b.recv::<Beta>());
        let woke = std::sync::Arc::new(VisitWake::default());
        let waker = woke.clone().into();
        let mut cx = core::task::Context::from_waker(&waker);
        let before_use = history();
        let other_holds_tool = grant.as_mut().poll(&mut cx);
        assert!(other_holds_tool.is_pending());
        assert_eq!(history(), before_use);
        assert!(net.queue_is_empty());
        tool.send::<Use>(&1).await?;
        capture.accepted(&net, A);
        assert_eq!(a.recv::<Use>().await?, 1);
        a.send::<Returned>(tool).await?;
        capture.accepted(&net, CABINET);
        let tool = cabinet.recv::<Returned>().await?;
        assert!(
            woke.0.swap(false, std::sync::atomic::Ordering::Relaxed),
            "tool progress must wake the other bench"
        );
        let before_grant = history();
        let returned = grant.as_mut().poll(&mut cx);
        assert!(returned.is_pending());
        assert_eq!(history(), before_grant);
        cabinet.send::<Beta>(tool).await?;
        capture.accepted(&net, B);
        assert!(
            woke.0.load(std::sync::atomic::Ordering::Relaxed),
            "delivery must wake the waiting recipient"
        );
        let before_ready = history();
        let granted = poll_fn(|cx| Poll::Ready(grant.as_mut().poll(cx))).await;
        record_visit_polls(
            "recv",
            [10, 11],
            [
                observed_poll(&other_holds_tool),
                observed_poll(&returned),
                observed_poll(&granted),
            ],
            [before_use, before_grant, before_ready, history()],
        );
        let Poll::Ready(result) = granted else {
            panic!("queued tool loan was not received")
        };
        result?
    };
    tool.send::<Use>(&2).await?;
    assert_eq!(b.recv::<Use>().await?, 2);
    b.send::<Returned>(tool).await?;
    let _returned = cabinet.recv::<Returned>().await?;
    assert!(net.queue_is_empty());
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_resolved_choice_preview_is_shared_by_the_holders_parallel_views()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::{
        Endpoint, EndpointError,
        runtime::resolver::{DecisionArm, ResolverRef},
    };
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type LeftData = g::Msg<1, ()>;
    type LeftNotice = g::Msg<2, ()>;
    type RightData = g::Msg<3, ()>;
    type RightNotice = g::Msg<4, ()>;
    type Returned<'r> = g::Msg<5, Endpoint<'r, 3>>;

    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::route(
                g::par(g::send::<0, 3, LeftData>(), g::send::<0, 1, LeftNotice>()),
                g::par(g::send::<0, 3, RightData>(), g::send::<0, 1, RightNotice>()),
            )
            .resolve::<0>(),
            g::send::<1, 0, Returned>(),
        ),
    );
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p3 = project::<3>(&global);

    for arm in [DecisionArm::Left, DecisionArm::Right] {
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1] = [[0; 32 * 1024]; 2];
        let mut s0 = SessionKitStorage::uninit();
        let mut s1 = SessionKitStorage::uninit();
        let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
        let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
        rv0.set_resolver(&p0, ResolverRef::<0>::decision_state(&arm, |arm| Ok(*arm)))
            .unwrap();
        let sid = SessionId::new(9400);
        let mut owner = rv0.enter(sid, &p0).unwrap();
        let db = rv0.enter(sid, &p3).unwrap();
        let mut worker = rv1.enter(sid, &p1).unwrap();

        let owner_run = async {
            owner.send::<Loan>(db).await?;
            let label = owner.offer().await?.label();
            {
                let [mut data, mut notice] = owner.par()?;
                match label {
                    1 | 2 => {
                        async {
                            async { (data.send::<LeftData>(&())).await };

                            async { (notice.send::<LeftNotice>(&())).await };
                        }
                        .await?;
                    }
                    3 | 4 => {
                        async {
                            async { (data.send::<RightData>(&())).await };

                            async { (notice.send::<RightNotice>(&())).await };
                        }
                        .await?;
                    }
                    _ => panic!("unexpected controller label"),
                }
            }
            let _returned = owner.recv::<Returned>().await?;
            Ok::<_, EndpointError>(())
        };
        let worker_run = async {
            let mut db = worker.recv::<Loan>().await?;
            let label = match hibana_runtime::race(
                async {
                    core::ops::ControlFlow::Break(
                        (async {
                            let branch = worker.offer().await?;
                            let label = branch.label();
                            drop(branch);
                            Ok::<_, EndpointError>(label)
                        })
                        .await,
                    )
                },
                async {
                    core::ops::ControlFlow::Continue(
                        (async {
                            let branch = db.offer().await?;
                            let label = branch.label();
                            drop(branch);
                            Ok::<_, EndpointError>(label)
                        })
                        .await,
                    )
                },
            )
            .await
            {
                core::ops::ControlFlow::Break(result) => result?,
                core::ops::ControlFlow::Continue(result) => result?,
            };
            {
                let [mut notice] = worker.par()?;
                let [mut data] = db.par()?;
                match label {
                    1 | 2 => {
                        async {
                            async { (data.recv::<LeftData>()).await };
                            async { (notice.recv::<LeftNotice>()).await };
                        }
                        .await?;
                    }
                    3 | 4 => {
                        async {
                            async { (data.recv::<RightData>()).await };
                            async { (notice.recv::<RightNotice>()).await };
                        }
                        .await?;
                    }
                    _ => panic!("unexpected received label"),
                }
            }
            worker.send::<Returned>(db).await?;
            Ok::<_, EndpointError>(())
        };
        {
            (async {
                async {
                    async { (owner_run).await };
                    async { (worker_run).await };
                }
                .await
            })
            .await
            .unwrap();
        };
        assert!(network.queue_is_empty());
    }
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_borrow_containing_a_choice_uses_its_other_views_preview()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::{
        Endpoint, EndpointError,
        runtime::resolver::{DecisionArm, ResolverRef},
    };
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type LeftData = g::Msg<1, ()>;
    type LeftNotice = g::Msg<2, ()>;
    type RightData = g::Msg<3, ()>;
    type RightNotice = g::Msg<4, ()>;
    type Returned<'r> = g::Msg<5, Endpoint<'r, 3>>;
    type Tick = g::Msg<6, ()>;
    type Ack = g::Msg<7, ()>;

    let global = g::par(
        g::seq(
            g::send::<0, 1, Loan>(),
            g::seq(
                g::route(
                    g::par(g::send::<0, 3, LeftData>(), g::send::<0, 1, LeftNotice>()),
                    g::par(g::send::<0, 3, RightData>(), g::send::<0, 1, RightNotice>()),
                )
                .resolve::<0>(),
                g::send::<1, 0, Returned>(),
            ),
        ),
        g::seq(g::send::<2, 0, Tick>(), g::send::<0, 2, Ack>()),
    );
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    for arm in [DecisionArm::Left, DecisionArm::Right] {
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
        let mut s0 = SessionKitStorage::uninit();
        let mut s1 = SessionKitStorage::uninit();
        let mut s2 = SessionKitStorage::uninit();
        let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
        let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
        let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
        rv0.set_resolver(&p0, ResolverRef::<0>::decision_state(&arm, |arm| Ok(*arm)))
            .unwrap();
        let sid = SessionId::new(9401);
        let mut owner = rv0.enter(sid, &p0).unwrap();
        let db = rv0.enter(sid, &p3).unwrap();
        let mut worker = rv1.enter(sid, &p1).unwrap();
        let mut peer = rv2.enter(sid, &p2).unwrap();

        let owner_run = async {
            let [mut work, mut ticks] = owner.par().expect("owner's outer parallel parts");
            async {
                async {
                    work.send::<Loan>(db).await?;
                    let label = work.offer().await?.label();
                    {
                        let [mut data, mut notice] =
                            work.par().expect("controller's selected parallel parts");
                        match label {
                            1 | 2 => {
                                async {
                                    async { (data.send::<LeftData>(&())).await };

                                    async { (notice.send::<LeftNotice>(&())).await };
                                }
                                .await?;
                            }
                            3 | 4 => {
                                async {
                                    async { (data.send::<RightData>(&())).await };

                                    async { (notice.send::<RightNotice>(&())).await };
                                }
                                .await?;
                            }
                            _ => panic!("unexpected controller label"),
                        }
                    }
                    let _returned = work.recv::<Returned>().await?;
                    Ok::<_, EndpointError>(())
                };

                async {
                    ticks.recv::<Tick>().await?;
                    ticks.send::<Ack>(&()).await?;
                    Ok::<_, EndpointError>(())
                };
            }
            .await?;
            Ok::<_, EndpointError>(())
        };
        let worker_run = async {
            let [mut work] = worker.par().expect("worker's outer parallel part");
            let mut db = work.recv::<Loan>().await?;
            {
                let [mut db_work] = db.par().expect("resource's outer parallel part");
                let label = match hibana_runtime::race(
                    async {
                        core::ops::ControlFlow::Break(
                            (async {
                                let branch = work.offer().await?;
                                let label = branch.label();
                                drop(branch);
                                Ok::<_, EndpointError>(label)
                            })
                            .await,
                        )
                    },
                    async {
                        core::ops::ControlFlow::Continue(
                            (async {
                                let branch = db_work.offer().await?;
                                let label = branch.label();
                                drop(branch);
                                Ok::<_, EndpointError>(label)
                            })
                            .await,
                        )
                    },
                )
                .await
                {
                    core::ops::ControlFlow::Break(result) => result?,
                    core::ops::ControlFlow::Continue(result) => result?,
                };
                {
                    let [mut notice] = work.par().expect("worker's selected parallel part");
                    let [mut data] = db_work.par().expect("resource's selected parallel part");
                    match label {
                        1 | 2 => {
                            async {
                                async { (data.recv::<LeftData>()).await };
                                async { (notice.recv::<LeftNotice>()).await };
                            }
                            .await?;
                        }
                        3 | 4 => {
                            async {
                                async { (data.recv::<RightData>()).await };

                                async { (notice.recv::<RightNotice>()).await };
                            }
                            .await?;
                        }
                        _ => panic!("unexpected received label"),
                    }
                }
            }
            work.send::<Returned>(db).await?;
            Ok::<_, EndpointError>(())
        };
        let peer_run = async {
            let [mut ticks] = peer.par().expect("peer's independent parallel part");
            ticks.send::<Tick>(&()).await?;
            ticks.recv::<Ack>().await?;
            Ok::<_, EndpointError>(())
        };
        let results = {
            (async {
                async {
                    async { Ok::<_, hibana::EndpointError>((owner_run).await) };
                    async { Ok::<_, hibana::EndpointError>((worker_run).await) };
                    async { Ok::<_, hibana::EndpointError>((peer_run).await) };
                }
                .await
                .expect("all child results are data")
            })
            .await
        };
        assert!(matches!(&results, (Ok(()), Ok(()), Ok(()))), "{results:?}");
        assert!(network.queue_is_empty());
    }
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_delegated_parallel_prefix_repeats_with_its_sequential_tail()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type LeftRead = g::Msg<1, ()>;
    type LeftNotice = g::Msg<2, ()>;
    type LeftValue = g::Msg<3, ()>;
    type RightRead = g::Msg<4, ()>;
    type RightValue = g::Msg<5, ()>;
    type TailRead = g::Msg<6, ()>;
    type TailNotice = g::Msg<7, ()>;
    type TailValue = g::Msg<8, ()>;
    type Return<'r> = g::Msg<9, Endpoint<'r, 3>>;
    let global = g::seq(
        g::send::<1, 0, Loan>(),
        g::seq(
            g::seq(
                g::par(
                    g::seq(
                        g::send::<3, 2, LeftRead>(),
                        g::seq(g::send::<0, 2, LeftNotice>(), g::send::<2, 3, LeftValue>()),
                    ),
                    g::seq(g::send::<3, 2, RightRead>(), g::send::<2, 3, RightValue>()),
                ),
                g::seq(
                    g::send::<3, 2, TailRead>(),
                    g::seq(g::send::<0, 2, TailNotice>(), g::send::<2, 3, TailValue>()),
                ),
            )
            .roll(),
            g::send::<0, 1, Return>(),
        ),
    );
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9389);
    let mut holder = rv0.enter(sid, &p0).unwrap();
    let mut owner = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let db = rv1.enter(sid, &p3).unwrap();
    {
        (async {
            async {
                async {
                    let mut db = holder.recv::<Loan>().await?;
                    for visit in 0..2 {
                        {
                            let [mut notice] = holder.par().unwrap_or_else(|error| {
                                panic!("holder par visit {visit}: {error:?}")
                            });
                            let [mut left, mut right] = db.par().unwrap_or_else(|error| {
                                panic!("resource par visit {visit}: {error:?}")
                            });
                            async {
                                async {
                                    left.send::<LeftRead>(&()).await?;
                                    notice.send::<LeftNotice>(&()).await?;
                                    left.recv::<LeftValue>().await?;
                                    Ok::<_, hibana::EndpointError>(())
                                };

                                async {
                                    right.send::<RightRead>(&()).await?;
                                    right.recv::<RightValue>().await?;
                                    Ok::<_, hibana::EndpointError>(())
                                };
                            }
                            .await?;
                        }
                        db.send::<TailRead>(&()).await?;
                        holder.send::<TailNotice>(&()).await?;
                        db.recv::<TailValue>().await?;
                    }
                    holder.send::<Return>(db).await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    owner.send::<Loan>(db).await?;
                    let db = owner.recv::<Return>().await?;
                    drop(db);
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    for visit in 0..2 {
                        {
                            let [mut left, mut right] = service.par().unwrap_or_else(|error| {
                                panic!("service par visit {visit}: {error:?}")
                            });
                            async {
                                async {
                                    left.recv::<LeftRead>().await?;
                                    left.recv::<LeftNotice>().await?;
                                    left.send::<LeftValue>(&()).await?;
                                    Ok::<_, hibana::EndpointError>(())
                                };

                                async {
                                    right.recv::<RightRead>().await?;
                                    right.send::<RightValue>(&()).await?;
                                    Ok::<_, hibana::EndpointError>(())
                                };
                            }
                            .await?;
                        }
                        service.recv::<TailRead>().await?;
                        service.recv::<TailNotice>().await?;
                        service.send::<TailValue>(&()).await?;
                    }
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

fn returned_resource_parallel_global() -> impl hibana::runtime::program::Projectable {
    use hibana::Endpoint;
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type VisitLoan<'r> = g::Msg<1, Endpoint<'r, 3>>;
    type LeftRead = g::Msg<2, u32>;
    type LeftNotice = g::Msg<3, u32>;
    type LeftValue = g::Msg<4, u32>;
    type RightRead = g::Msg<5, u32>;
    type RightNotice = g::Msg<6, u32>;
    type RightValue = g::Msg<7, u32>;
    type VisitReturn<'r> = g::Msg<8, Endpoint<'r, 3>>;
    type FinalReturn<'r> = g::Msg<9, Endpoint<'r, 3>>;
    g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::seq(
                g::send::<1, 0, VisitLoan>(),
                g::seq(
                    g::par(
                        g::seq(
                            g::send::<3, 2, LeftRead>(),
                            g::seq(g::send::<0, 2, LeftNotice>(), g::send::<2, 3, LeftValue>()),
                        ),
                        g::seq(
                            g::send::<3, 2, RightRead>(),
                            g::seq(
                                g::send::<0, 2, RightNotice>(),
                                g::send::<2, 3, RightValue>(),
                            ),
                        ),
                    ),
                    g::send::<0, 1, VisitReturn>(),
                ),
            )
            .roll(),
            g::send::<1, 0, FinalReturn>(),
        ),
    )
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_returned_resource_and_its_holder_borrow_both_parallel_arms_on_each_visit()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type VisitLoan<'r> = g::Msg<1, Endpoint<'r, 3>>;
    type LeftRead = g::Msg<2, u32>;
    type LeftNotice = g::Msg<3, u32>;
    type LeftValue = g::Msg<4, u32>;
    type RightRead = g::Msg<5, u32>;
    type RightNotice = g::Msg<6, u32>;
    type RightValue = g::Msg<7, u32>;
    type VisitReturn<'r> = g::Msg<8, Endpoint<'r, 3>>;
    type FinalReturn<'r> = g::Msg<9, Endpoint<'r, 3>>;
    let global = returned_resource_parallel_global();
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9393);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let db = rv0.enter(sid, &p3).unwrap();
    {
        (async {
            async {
                async {
                    assert!(owner.par::<2>().is_err(), "the initial loan is required");
                    owner.send::<Loan>(db).await?;
                    for visit in 0..2 {
                        let mut db = owner.recv::<VisitLoan>().await?;
                        {
                            let [mut left_notice, mut right_notice] =
                                owner.par().unwrap_or_else(|error| {
                                    panic!("holder par visit={visit}: {error:?}")
                                });
                            let [mut left_db, mut right_db] = db.par().unwrap_or_else(|error| {
                                panic!("resource par visit={visit}: {error:?}")
                            });
                            let (left, right) = async {
                                async {
                                    left_db.send::<LeftRead>(&visit).await?;
                                    left_notice.send::<LeftNotice>(&10).await?;
                                    left_db.recv::<LeftValue>().await
                                };

                                async {
                                    right_db.send::<RightRead>(&visit).await?;
                                    right_notice.send::<RightNotice>(&20).await?;
                                    right_db.recv::<RightValue>().await
                                };
                            }
                            .await?;
                            assert_eq!((left, right), (visit + 10, visit + 20));
                        }
                        owner.send::<VisitReturn>(db).await?;
                    }
                    drop(owner.recv::<FinalReturn>().await?);
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    let mut db = worker.recv::<Loan>().await?;
                    for _ in 0..2 {
                        worker.send::<VisitLoan>(db).await?;
                        db = worker.recv::<VisitReturn>().await?;
                    }
                    worker.send::<FinalReturn>(db).await
                };

                async {
                    for visit in 0..2 {
                        let [mut left, mut right] = service
                            .par()
                            .unwrap_or_else(|error| panic!("service par visit={visit}: {error:?}"));
                        async {
                            async {
                                let read = left.recv::<LeftRead>().await?;
                                let notice = left.recv::<LeftNotice>().await?;
                                left.send::<LeftValue>(&(read + notice)).await
                            };

                            async {
                                let read = right.recv::<RightRead>().await?;
                                let notice = right.recv::<RightNotice>().await?;
                                right.send::<RightValue>(&(read + notice)).await
                            };
                        }
                        .await?;
                    }
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_retained_completion_cannot_send_before_the_next_visits_own_loan()
-> core::result::Result<(), hibana::EndpointError> {
    use core::{future::Future, task::Poll};
    use hibana::Endpoint;
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type VisitLoan<'r> = g::Msg<1, Endpoint<'r, 3>>;
    type LeftRead = g::Msg<2, u32>;
    type LeftNotice = g::Msg<3, u32>;
    type LeftValue = g::Msg<4, u32>;
    type RightRead = g::Msg<5, u32>;
    type RightNotice = g::Msg<6, u32>;
    type RightValue = g::Msg<7, u32>;
    type VisitReturn<'r> = g::Msg<8, Endpoint<'r, 3>>;
    let global = returned_resource_parallel_global();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9394);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let db = rv0.enter(sid, &p3).unwrap();
    {
        (async {
            owner.send::<Loan>(db).await.unwrap();
            let mut db = worker.recv::<Loan>().await.unwrap();
            for visit in 0..2 {
                worker.send::<VisitLoan>(db).await.unwrap();
                db = owner.recv::<VisitLoan>().await.unwrap();
                {
                    let [mut left_notice, mut right_notice] = owner.par().unwrap();
                    let [mut left_db, mut right_db] = db.par().unwrap();
                    let [mut left_service, mut right_service] = service.par().unwrap();
                    async {
                        async {
                            left_db.send::<LeftRead>(&visit).await?;
                            hibana_runtime::yield_now().await;
                            let value = left_service.recv::<LeftRead>().await?;
                            left_notice.send::<LeftNotice>(&10).await?;
                            let notice = left_service.recv::<LeftNotice>().await?;
                            left_service.send::<LeftValue>(&(value + notice)).await?;
                            assert_eq!(left_db.recv::<LeftValue>().await?, visit + 10);
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            right_db.send::<RightRead>(&visit).await?;
                            hibana_runtime::yield_now().await;
                            let value = right_service.recv::<RightRead>().await?;
                            right_notice.send::<RightNotice>(&20).await?;
                            let notice = right_service.recv::<RightNotice>().await?;
                            right_service.send::<RightValue>(&(value + notice)).await?;
                            assert_eq!(right_db.recv::<RightValue>().await?, visit + 20);
                            Ok::<_, hibana::EndpointError>(())
                        };
                    }
                    .await
                    .unwrap();
                }
                owner.send::<VisitReturn>(db).await.unwrap();
                db = worker.recv::<VisitReturn>().await.unwrap();
            }
            assert!(network.queue_is_empty());
            let future = owner.send::<LeftNotice>(&99);
            let mut future = core::pin::pin!(future);
            let result = core::future::poll_fn(|cx| Poll::Ready(future.as_mut().poll(cx))).await;
            assert!(
                matches!(result, Poll::Ready(Err(_))),
                "next visit skipped its loan: {result:?}"
            );
            assert!(
                network.queue_is_empty(),
                "an out-of-order notice reached the service"
            );
        })
        .await;
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn alternate_visit_fragment_waits_for_its_same_role_sibling()
-> Result<(), hibana::EndpointError> {
    use core::{future::poll_fn, pin::pin, task::Poll};

    let global = g::par(
        g::send::<0, 1, Tick>(),
        g::seq(g::send::<0, 1, Work>(), g::send::<0, 1, Ack>()),
    )
    .roll();
    let sender_program = project::<0>(&global);
    let receiver_program = project::<1>(&global);
    record_contracts("fragment", &sender_program);
    let network = common::TestTransport::new();
    let capture = VisitCapture::default();
    let observe_sender = |event| capture.taps.borrow_mut().push((0, event));
    let observe_receiver = |event| capture.taps.borrow_mut().push((1, event));
    let [mut sender_slab, mut receiver_slab] = [[0; 32 * 1024]; 2];
    let mut sender_storage = SessionKitStorage::uninit();
    let mut receiver_storage = SessionKitStorage::uninit();
    let sender_runtime = sender_storage
        .init()
        .rendezvous(&mut sender_slab, network.clone())
        .unwrap();
    let receiver_runtime = receiver_storage
        .init()
        .rendezvous(&mut receiver_slab, network.clone())
        .unwrap();
    sender_runtime.observe(&observe_sender);
    receiver_runtime.observe(&observe_receiver);
    let session = SessionId::new(9317);
    let history = || {
        capture.history(
            session,
            [
                sender_runtime.tap().checkpoint(),
                receiver_runtime.tap().checkpoint(),
            ],
        )
    };
    let mut sender = sender_runtime.enter(session, &sender_program).unwrap();
    let mut receiver = receiver_runtime.enter(session, &receiver_program).unwrap();
    let [mut ticks, mut work] = sender.par()?;

    ticks.send::<Tick>(&()).await?;
    capture.accepted(&network, 1);
    receiver.recv::<Tick>().await?;
    work.send::<Work>(&()).await?;
    capture.accepted(&network, 1);
    receiver.recv::<Work>().await?;
    let before_own = history();
    let own = {
        let mut premature = pin!(work.send::<Work>(&()));
        let poll = poll_fn(|cx| Poll::Ready(premature.as_mut().poll(cx))).await;
        assert!(matches!(&poll, Poll::Ready(Err(e)) if e.is_unavailable()));
        observed_poll(&poll)
    };
    assert_eq!(history(), before_own);
    work.send::<Ack>(&()).await?;
    capture.accepted(&network, 1);
    receiver.recv::<Ack>().await?;

    work.send::<Work>(&()).await?;
    capture.accepted(&network, 1);
    receiver.recv::<Work>().await?;
    work.send::<Ack>(&()).await?;
    capture.accepted(&network, 1);
    receiver.recv::<Ack>().await?;
    let before_wait = history();
    {
        let mut next = pin!(work.send::<Work>(&()));
        let woke = std::sync::Arc::new(VisitWake::default());
        let waker = std::task::Waker::from(woke.clone());
        let waiting = next
            .as_mut()
            .poll(&mut core::task::Context::from_waker(&waker));
        assert!(
            waiting.is_pending(),
            "only the sibling still owes Tick: {waiting:?}"
        );
        assert_eq!(history(), before_wait);
        assert!(network.queue_is_empty());
        ticks.send::<Tick>(&()).await?;
        assert!(woke.0.load(std::sync::atomic::Ordering::Relaxed));
        capture.accepted(&network, 1);
        receiver.recv::<Tick>().await?;
        let before_ready = history();
        let completed = poll_fn(|cx| Poll::Ready(next.as_mut().poll(cx))).await;
        assert!(matches!(completed, Poll::Ready(Ok(()))));
        capture.accepted(&network, 1);
        record_observation(&format!(
            "fragment {own} {} {} | {}",
            observed_poll(&waiting),
            observed_poll(&completed),
            [before_own, before_wait, before_ready, history()].join(" | ")
        ));
    }
    receiver.recv::<Work>().await?;
    work.send::<Ack>(&()).await?;
    receiver.recv::<Ack>().await?;
    ticks.send::<Tick>(&()).await?;
    receiver.recv::<Tick>().await?;
    assert!(network.queue_is_empty());
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_parallel_repeat_can_continue_before_an_enclosing_choice_restarts()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};
    type First = g::Msg<140, ()>;
    type FirstReply = g::Msg<141, ()>;
    type Second = g::Msg<142, ()>;
    type SecondReply = g::Msg<143, ()>;
    type Other = g::Msg<144, ()>;
    type OtherReply = g::Msg<145, ()>;
    let global = g::route(
        g::par(
            g::seq(g::send::<0, 1, First>(), g::send::<1, 0, FirstReply>()),
            g::seq(g::send::<0, 1, Second>(), g::send::<1, 0, SecondReply>()),
        )
        .roll(),
        g::seq(g::send::<0, 1, Other>(), g::send::<1, 0, OtherReply>()),
    )
    .resolve::<0>()
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1] = [[0; 32 * 1024]; 2];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    rv0.set_resolver(
        &p0,
        ResolverRef::<0>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(9392);
    let mut sender = rv0.enter(sid, &p0).unwrap();
    let mut receiver = rv1.enter(sid, &p1).unwrap();
    {
        (async {
            async {
                async {
                    assert_eq!(sender.offer().await?.label(), 140);
                    for _ in 0..2 {
                        let [mut first, mut second] = sender.par()?;
                        async {
                            async {
                                first.send::<First>(&()).await?;
                                first.recv::<FirstReply>().await
                            };

                            async {
                                second.send::<Second>(&()).await?;
                                second.recv::<SecondReply>().await
                            };
                        }
                        .await?;
                    }
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    assert_eq!(receiver.offer().await?.label(), 140);
                    for visit in 0..2 {
                        let [mut first, mut second] = receiver.par().unwrap_or_else(|error| {
                            panic!("receiver par visit={visit}: {error:?}")
                        });
                        async {
                            async {
                                first.recv::<First>().await?;
                                first.send::<FirstReply>(&()).await
                            };

                            async {
                                second.recv::<Second>().await?;
                                second.send::<SecondReply>(&()).await
                            };
                        }
                        .await?;
                    }
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_rolled_parallel_borrow_can_repeat_before_its_sequential_tail()
-> core::result::Result<(), hibana::EndpointError> {
    type RequestA = g::Msg<120, ()>;
    type ReplyA = g::Msg<121, ()>;
    type RequestB = g::Msg<122, ()>;
    type ReplyB = g::Msg<123, ()>;
    type Tail = g::Msg<124, ()>;
    type TailReply = g::Msg<125, ()>;
    type Outside = g::Msg<126, ()>;
    type OutsideReply = g::Msg<127, ()>;
    let global = g::par(
        g::seq(
            g::par(
                g::seq(g::send::<0, 1, RequestA>(), g::send::<1, 0, ReplyA>()),
                g::seq(g::send::<0, 1, RequestB>(), g::send::<1, 0, ReplyB>()).roll(),
            )
            .roll(),
            g::seq(g::send::<0, 1, Tail>(), g::send::<1, 0, TailReply>()),
        ),
        g::seq(g::send::<0, 1, Outside>(), g::send::<1, 0, OutsideReply>()),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1] = [[0; 32 * 1024]; 2];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let sid = SessionId::new(9391);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    {
        (async {
            let [mut flow_a, mut outside_a] = a.par()?;
            let [mut flow_b, mut outside_b] = b.par()?;
            async {
                async {
                    for visit in 0..2 {
                        let [mut first, mut repeated] = flow_a
                            .par()
                            .unwrap_or_else(|error| panic!("sender par visit={visit}: {error:?}"));
                        async {
                            async {
                                first.send::<RequestA>(&()).await?;
                                first.recv::<ReplyA>().await?;
                                Ok::<_, hibana::EndpointError>(())
                            };

                            async {
                                for _ in 0..2 {
                                    repeated.send::<RequestB>(&()).await?;
                                    repeated.recv::<ReplyB>().await?;
                                }
                                Ok::<_, hibana::EndpointError>(())
                            };
                        }
                        .await?;
                    }
                    flow_a.send::<Tail>(&()).await?;
                    flow_a.recv::<TailReply>().await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    for visit in 0..2 {
                        let [mut first, mut repeated] = flow_b.par().unwrap_or_else(|error| {
                            panic!("receiver par visit={visit}: {error:?}")
                        });
                        async {
                            async {
                                first.recv::<RequestA>().await?;
                                first.send::<ReplyA>(&()).await?;
                                Ok::<_, hibana::EndpointError>(())
                            };

                            async {
                                for _ in 0..2 {
                                    repeated.recv::<RequestB>().await?;
                                    repeated.send::<ReplyB>(&()).await?;
                                }
                                Ok::<_, hibana::EndpointError>(())
                            };
                        }
                        .await?;
                    }
                    flow_b.recv::<Tail>().await?;
                    flow_b.send::<TailReply>(&()).await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    outside_a.send::<Outside>(&()).await?;
                    outside_a.recv::<OutsideReply>().await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async {
                    outside_b.recv::<Outside>().await?;
                    outside_b.send::<OutsideReply>(&()).await?;
                    Ok::<_, hibana::EndpointError>(())
                };
            }
            .await?;
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_parallel_borrow_rejects_its_own_cross_lane_prefix()
-> core::result::Result<(), hibana::EndpointError> {
    type Note = g::Msg<246, ()>;
    let global = g::par(
        g::seq(
            g::send::<0, 1, Prefix>(),
            g::par(
                g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()),
                g::send::<0, 2, Tick>(),
            )
            .roll(),
        ),
        g::send::<0, 3, Note>(),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2, mut slab3] = [[0; 32 * 1024]; 4];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let mut storage3 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let rv3 = storage3
        .init()
        .rendezvous(&mut slab3, network.clone())
        .unwrap();
    let sid = SessionId::new(9390);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    let mut d = rv3.enter(sid, &p3).unwrap();
    {
        for _ in 0..2 {
            let [mut flow, mut note] = a.par().unwrap();
            async {
                async {
                    flow.send::<Prefix>(&()).await?;
                    let [mut work, mut tick] = flow.par()?;
                    async {
                        async {
                            work.send::<Work>(&()).await?;
                            work.recv::<Ack>().await?;
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async { (tick.send::<Tick>(&())).await };
                    }
                    .await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async { (note.send::<Note>(&())).await };

                async {
                    b.recv::<Prefix>().await?;
                    b.recv::<Work>().await?;
                    b.send::<Ack>(&()).await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async { (c.recv::<Tick>()).await };

                async { (d.recv::<Note>()).await };
            }
            .await
            .unwrap();
        }
        assert!(network.queue_is_empty());
        let [mut flow, _note] = a.par().unwrap();
        let result = (flow.send::<Tick>(&())).await;
        assert!(result.is_err());
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_child_repeat_keeps_its_prefix_on_another_lane()
-> core::result::Result<(), hibana::EndpointError> {
    {
        type TailA = g::Msg<244, ()>;
        type TailB = g::Msg<245, ()>;
        let global = g::seq(
            g::send::<0, 1, Prefix>(),
            g::seq(
                g::par(g::send::<0, 1, Work>(), g::send::<0, 2, Tick>()).roll(),
                g::par(g::send::<0, 1, TailA>(), g::send::<0, 2, TailB>()),
            ),
        )
        .roll();
        assert_eq!(g::diagnose(&global), None);
        let p0 = project::<0>(&global);
        let p1 = project::<1>(&global);
        let p2 = project::<2>(&global);
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
        let mut s0 = SessionKitStorage::uninit();
        let mut s1 = SessionKitStorage::uninit();
        let mut s2 = SessionKitStorage::uninit();
        let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
        let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
        let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
        let sid = SessionId::new(9303);
        let mut a = rv0.enter(sid, &p0).unwrap();
        let mut b = rv1.enter(sid, &p1).unwrap();
        let mut c = rv2.enter(sid, &p2).unwrap();
        a.send::<Prefix>(&()).await.unwrap();
        b.recv::<Prefix>().await.unwrap();
        {
            let [mut work, mut tick] = a.par().unwrap();
            async {
                async { (work.send::<Work>(&())).await };

                async { (tick.send::<Tick>(&())).await };

                async { (b.recv::<Work>()).await };

                async { (c.recv::<Tick>()).await };
            }
            .await
            .unwrap();
        }
        {
            let [mut tail_a, mut tail_b] = a.par().unwrap();
            async {
                async { (tail_a.send::<TailA>(&())).await };

                async { (tail_b.send::<TailB>(&())).await };

                async { (b.recv::<TailA>()).await };

                async { (c.recv::<TailB>()).await };
            }
            .await
            .unwrap();
        }
        // Probe the second lane first, after both continuation lanes completed.
        a.send::<Tick>(&())
            .await
            .expect("the child retains its prefix on another lane");
        c.recv::<Tick>().await.unwrap();
        a.send::<Work>(&()).await.unwrap();
        b.recv::<Work>().await.unwrap();
        a.send::<Prefix>(&()).await.unwrap();
        b.recv::<Prefix>().await.unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn an_inner_repeat_after_a_same_lane_tail_keeps_its_outer_prefix()
-> core::result::Result<(), hibana::EndpointError> {
    {
        let global = g::seq(
            g::send::<0, 1, Prefix>(),
            g::seq(
                g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
                g::send::<0, 1, Tick>(),
            ),
        )
        .roll();
        assert_eq!(g::diagnose(&global), None);
        let p0 = project::<0>(&global);
        let p1 = project::<1>(&global);
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1] = [[0; 32 * 1024]; 2];
        let mut storage0 = SessionKitStorage::uninit();
        let mut storage1 = SessionKitStorage::uninit();
        let rv0 = storage0
            .init()
            .rendezvous(&mut slab0, network.clone())
            .unwrap();
        let rv1 = storage1
            .init()
            .rendezvous(&mut slab1, network.clone())
            .unwrap();
        let sid = SessionId::new(9301);
        let mut a = rv0.enter(sid, &p0).unwrap();
        let mut b = rv1.enter(sid, &p1).unwrap();
        (async {
            for _ in 0..2 {
                a.send::<Prefix>(&()).await?;
                b.recv::<Prefix>().await?;
                a.send::<Work>(&()).await?;
                b.recv::<Work>().await?;
                b.send::<Ack>(&()).await?;
                a.recv::<Ack>().await?;
                a.send::<Tick>(&()).await?;
                b.recv::<Tick>().await?;
                // Continue the child within this same enclosing visit.
                a.send::<Work>(&())
                    .await
                    .expect("continue the old inner send after the tail");
                b.recv::<Work>()
                    .await
                    .expect("receive the continued inner work");
                b.send::<Ack>(&())
                    .await
                    .expect("reply in the continued inner visit");
                a.recv::<Ack>()
                    .await
                    .expect("receive the continued inner reply");
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_delegated_child_after_a_same_lane_tail_keeps_its_outer_prefix()
-> core::result::Result<(), hibana::EndpointError> {
    {
        use hibana::Endpoint;
        type Loan<'a> = g::Msg<238, Endpoint<'a, 3>>;
        type Read = g::Msg<239, u32>;
        type Value = g::Msg<240, u32>;
        let global = g::seq(
            g::send::<0, 1, Prefix>(),
            g::seq(
                g::seq(
                    g::send::<0, 1, Loan>(),
                    g::seq(
                        g::send::<3, 2, Read>(),
                        g::seq(g::send::<2, 3, Value>(), g::send::<1, 0, Loan>()),
                    ),
                )
                .roll(),
                g::send::<0, 1, Tick>(),
            ),
        )
        .roll();
        assert_eq!(g::diagnose(&global), None);
        let p0 = project::<0>(&global);
        let p1 = project::<1>(&global);
        let p2 = project::<2>(&global);
        let p3 = project::<3>(&global);
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
        let mut storage0 = SessionKitStorage::uninit();
        let mut storage1 = SessionKitStorage::uninit();
        let mut storage2 = SessionKitStorage::uninit();
        let rv0 = storage0
            .init()
            .rendezvous(&mut slab0, network.clone())
            .unwrap();
        let rv1 = storage1
            .init()
            .rendezvous(&mut slab1, network.clone())
            .unwrap();
        let rv2 = storage2
            .init()
            .rendezvous(&mut slab2, network.clone())
            .unwrap();
        let sid = SessionId::new(9302);
        let mut owner = rv0.enter(sid, &p0).unwrap();
        let mut worker = rv1.enter(sid, &p1).unwrap();
        let mut service = rv2.enter(sid, &p2).unwrap();
        let mut db = rv0.enter(sid, &p3).unwrap();
        (async {
            for visit in 0..2 {
                owner.send::<Prefix>(&()).await?;
                worker.recv::<Prefix>().await?;
                for child in 0..2 {
                    owner
                        .send::<Loan>(db)
                        .await
                        .expect("loan within the current outer visit");
                    db = worker.recv::<Loan>().await?;
                    db.send::<Read>(&(10 * visit + child)).await?;
                    let number = service.recv::<Read>().await?;
                    service.send::<Value>(&(number + 1)).await?;
                    assert_eq!(db.recv::<Value>().await?, number + 1);
                    worker.send::<Loan>(db).await?;
                    db = owner.recv::<Loan>().await?;
                    if child == 0 {
                        owner.send::<Tick>(&()).await?;
                        worker.recv::<Tick>().await?;
                    }
                }
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_single_fragment_still_requires_a_parallel_source()
-> core::result::Result<(), hibana::EndpointError> {
    let global = g::seq(g::send::<0, 1, Work>(), g::send::<0, 1, Tick>());
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = common::TestTransport::new();
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    let sid = SessionId::new(9300);
    let mut a = rv.enter(sid, &p0).unwrap();
    let mut b = rv.enter(sid, &p1).unwrap();
    {
        assert!(a.par::<1>().is_err());
        a.send::<Work>(&()).await.unwrap();
        b.recv::<Work>().await.unwrap();
        a.send::<Tick>(&()).await.unwrap();
        b.recv::<Tick>().await.unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn separate_endpoint_views_enter_the_same_parallel_repeat()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan = g::Msg<235, Endpoint<'static, 3>>;
    type Read = g::Msg<236, u32>;
    type Value = g::Msg<237, u32>;
    let global = g::seq(
        g::seq(g::send::<0, 1, Loan>(), g::send::<1, 0, Loan>()),
        g::par(
            g::seq(g::send::<3, 2, Read>(), g::send::<2, 3, Value>()).roll(),
            g::send::<0, 1, Tick>(),
        )
        .roll(),
    );
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    let sid = SessionId::new(9299);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let mut db = rv0.enter(sid, &p3).unwrap();
    {
        owner.send::<Loan>(db).await.unwrap();
        db = worker.recv::<Loan>().await.unwrap();
        worker.send::<Loan>(db).await.unwrap();
        db = owner.recv::<Loan>().await.unwrap();
        (async {
            for visit in 0..3 {
                let [mut reads] = db.par()?;
                let [mut sent_tick] = owner.par()?;
                let [mut jobs] = service.par()?;
                let [mut received_tick] = worker.par()?;
                if visit == 1 {
                    network.pause_send(3);
                }
                async {
                    async {
                        for value in [7, 11] {
                            reads.send::<Read>(&value).await?;
                            assert_eq!(reads.recv::<Value>().await?, value + 1);
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };

                    async {
                        sent_tick.send::<Tick>(&()).await?;
                        if visit == 1 {
                            assert!(network.paused_send_is_waiting(3));
                            network.resume_send();
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };

                    async {
                        for _ in 0..2 {
                            let value = jobs.recv::<Read>().await?;
                            jobs.send::<Value>(&(value + 1)).await?;
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };

                    async { (received_tick.recv::<Tick>()).await };
                }
                .await?;
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

fn global() -> impl hibana::runtime::program::Projectable {
    g::seq(
        g::send::<0, 1, Prefix>(),
        g::par(
            g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
            g::send::<0, 2, Tick>(),
        )
        .roll(),
    )
    .roll()
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_choice_wrapped_parallel_repeat_keeps_its_repeat_origin()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};
    type OtherWork = g::Msg<241, ()>;
    type OtherAck = g::Msg<242, ()>;
    type OtherTick = g::Msg<243, ()>;
    let global = g::route(
        g::par(
            g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
            g::send::<0, 2, Tick>(),
        ),
        g::par(
            g::seq(g::send::<0, 1, OtherWork>(), g::send::<1, 0, OtherAck>()).roll(),
            g::send::<0, 2, OtherTick>(),
        ),
    )
    .resolve::<7>()
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let input = (
        core::cell::Cell::new(DecisionArm::Left),
        core::cell::Cell::new(0usize),
    );
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    rv0.set_resolver(
        &p0,
        ResolverRef::<7>::decision_state(&input, |(choice, calls)| {
            calls.set(calls.get() + 1);
            Ok(choice.get())
        }),
    )
    .unwrap();
    let sid = SessionId::new(9297);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    {
        (async {
            for choice in [
                DecisionArm::Left,
                DecisionArm::Left,
                DecisionArm::Right,
                DecisionArm::Right,
                DecisionArm::Left,
            ] {
                input.0.set(choice);
                async {
                    async {
                        let label = a.offer().await?.label();
                        assert_eq!(
                            label,
                            if choice == DecisionArm::Left {
                                232
                            } else {
                                241
                            },
                            "a fresh outer visit must use its current resolver input"
                        );
                        match label {
                            232 => {
                                let [mut exchanges, mut tick] = a.par()?;
                                async {
                                    async {
                                        for _ in 0..2 {
                                            exchanges.send::<Work>(&()).await?;
                                            exchanges.recv::<Ack>().await?;
                                        }
                                        Ok::<_, hibana::EndpointError>(())
                                    };

                                    async { (tick.send::<Tick>(&())).await };
                                }
                                .await?;
                            }
                            241 => {
                                let [mut exchanges, mut tick] = a.par()?;
                                async {
                                    async {
                                        for _ in 0..2 {
                                            exchanges.send::<OtherWork>(&()).await?;
                                            exchanges.recv::<OtherAck>().await?;
                                        }
                                        Ok::<_, hibana::EndpointError>(())
                                    };

                                    async { (tick.send::<OtherTick>(&())).await };
                                }
                                .await?;
                            }
                            label => panic!("unexpected controller branch {label}"),
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };

                    async {
                        let label = b.offer().await?.label();
                        match label {
                            232 => {
                                for _ in 0..2 {
                                    b.recv::<Work>().await?;
                                    b.send::<Ack>(&()).await?;
                                }
                            }
                            241 => {
                                for _ in 0..2 {
                                    b.recv::<OtherWork>().await?;
                                    b.send::<OtherAck>(&()).await?;
                                }
                            }
                            label => panic!("unexpected exchange branch {label}"),
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };

                    async {
                        let label = c.offer().await?.label();
                        match label {
                            234 => c.recv::<Tick>().await?,
                            243 => c.recv::<OtherTick>().await?,
                            label => panic!("unexpected notification branch {label}"),
                        }
                        Ok::<_, hibana::EndpointError>(())
                    };
                }
                .await?;
            }
            assert_eq!(input.1.get(), 5, "one resolver call per outer visit");
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_live_parallel_repeat_offers_the_ready_sibling_while_an_exchange_waits()
-> core::result::Result<(), hibana::EndpointError> {
    use core::{future::Future, pin::pin, task::Poll};
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};
    type OtherWork = g::Msg<241, ()>;
    type OtherAck = g::Msg<242, ()>;
    type OtherTick = g::Msg<243, ()>;
    let global = g::route(
        g::par(
            g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
            g::send::<0, 2, Tick>(),
        ),
        g::par(
            g::seq(g::send::<0, 1, OtherWork>(), g::send::<1, 0, OtherAck>()).roll(),
            g::send::<0, 2, OtherTick>(),
        ),
    )
    .resolve::<7>()
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    rv0.set_resolver(
        &p0,
        ResolverRef::<7>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(9299);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    for _ in 0..2 {
        a.send::<Work>(&()).await?;
        b.recv::<Work>().await?;
        b.send::<Ack>(&()).await?;
        a.recv::<Ack>().await?;
    }
    a.send::<Tick>(&()).await?;
    c.recv::<Tick>().await?;
    a.send::<Work>(&()).await?;
    std::future::poll_fn(|cx| {
        let mut offered = pin!(a.offer());
        match offered.as_mut().poll(cx) {
            Poll::Ready(Ok(branch)) => assert_eq!(branch.label(), 234),
            Poll::Ready(Err(error)) => panic!("ready parallel sibling was rejected: {error:?}"),
            Poll::Pending => panic!("ready parallel sibling was hidden behind the exchange"),
        }
        Poll::Ready(())
    })
    .await;
    a.send::<Tick>(&()).await?;
    c.recv::<Tick>().await?;
    b.recv::<Work>().await?;
    b.send::<Ack>(&()).await?;
    a.recv::<Ack>().await?;
    assert!(network.queue_is_empty());
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn an_outgoing_tail_keeps_the_completed_parent_after_a_late_parallel_restart()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};
    type LeftHead = g::Msg<1, ()>;
    type RightHead = g::Msg<2, ()>;
    type Query = g::Msg<3, ()>;
    type Answer = g::Msg<4, ()>;
    type Rejected = g::Msg<5, ()>;
    type Rework = g::Msg<6, ()>;
    type Done = g::Msg<7, ()>;
    type Visit = g::Msg<8, ()>;
    type Stop = g::Msg<9, ()>;
    type LeftDone = g::Msg<10, ()>;
    let checked = || g::seq(g::send::<1, 2, Query>(), g::send::<2, 1, Answer>());
    let review = g::route(
        g::seq(
            g::send::<0, 1, LeftHead>(),
            g::seq(checked(), g::send::<1, 0, LeftDone>()),
        ),
        g::seq(
            g::send::<0, 1, RightHead>(),
            g::seq(
                g::seq(
                    checked(),
                    g::seq(g::send::<1, 0, Rejected>(), g::send::<0, 1, Rework>()),
                )
                .roll(),
                g::send::<0, 1, Done>(),
            ),
        ),
    )
    .resolve::<7>();
    let global = g::seq(
        g::par(review, g::send::<2, 0, Visit>()).roll(),
        g::send::<2, 0, Stop>(),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    rv0.set_resolver(
        &p0,
        ResolverRef::<7>::decision_state(&(), |_| Ok(DecisionArm::Right)),
    )
    .unwrap();
    let sid = SessionId::new(9300);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    for _ in 0..2 {
        a.send::<RightHead>(&()).await?;
        b.recv::<RightHead>().await?;
        for _ in 0..2 {
            b.send::<Query>(&()).await?;
            c.recv::<Query>().await?;
            c.send::<Answer>(&()).await?;
            b.recv::<Answer>().await?;
            b.send::<Rejected>(&()).await?;
            a.recv::<Rejected>().await?;
            a.send::<Rework>(&()).await?;
            b.recv::<Rework>().await?;
        }
        a.send::<Done>(&()).await?;
        b.recv::<Done>().await?;
        c.send::<Visit>(&()).await?;
        a.recv::<Visit>().await?;
    }
    c.send::<Stop>(&()).await?;
    a.recv::<Stop>().await?;
    assert!(network.queue_is_empty());
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn borrowing_an_old_parallel_continuation_keeps_its_outer_prefix()
-> core::result::Result<(), hibana::EndpointError> {
    let global = g::seq(
        g::send::<0, 1, Prefix>(),
        g::par(
            g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
            g::send::<0, 2, Tick>(),
        ),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    let sid = SessionId::new(9298);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    {
        (async {
            for _ in 0..2 {
                a.send::<Prefix>(&()).await?;
                b.recv::<Prefix>().await?;
                {
                    let [mut exchanges, mut tick] = a.par()?;
                    async {
                        async {
                            exchanges.send::<Work>(&()).await?;
                            exchanges.recv::<Ack>().await?;
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async { (tick.send::<Tick>(&())).await };

                        async {
                            b.recv::<Work>().await?;
                            b.send::<Ack>(&()).await?;
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async { (c.recv::<Tick>()).await };
                    }
                    .await?;
                }
                {
                    let [mut exchanges, _completed_tick] = a.par()?;
                    async {
                        async {
                            exchanges.send::<Work>(&()).await?;
                            exchanges.recv::<Ack>().await?;
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            b.recv::<Work>().await?;
                            b.send::<Ack>(&()).await?;
                            Ok::<_, hibana::EndpointError>(())
                        };
                    }
                    .await?;
                }
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_new_parallel_visit_requires_its_own_sequential_prefix()
-> core::result::Result<(), hibana::EndpointError> {
    let global = g::par(
        g::seq(
            g::send::<0, 1, Prefix>(),
            g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
        ),
        g::send::<0, 2, Tick>(),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9288);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    {
        for _ in 0..2 {
            let [mut exchanges, mut tick] = a.par().unwrap();
            async {
                async {
                    exchanges.send::<Prefix>(&()).await?;
                    exchanges.send::<Work>(&()).await?;
                    exchanges.recv::<Ack>().await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async { (tick.send::<Tick>(&())).await };

                async {
                    b.recv::<Prefix>().await?;
                    b.recv::<Work>().await?;
                    b.send::<Ack>(&()).await?;
                    Ok::<_, hibana::EndpointError>(())
                };

                async { (c.recv::<Tick>()).await };
            }
            .await
            .unwrap();
        }
        assert!(network.queue_is_empty());
        let [mut exchanges, _tick] = a.par().unwrap();
        assert!(exchanges.send::<Work>(&()).await.is_err());
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn nested_parallel_borrows_reenter_the_same_global()
-> core::result::Result<(), hibana::EndpointError> {
    {
        let global = global();
        let p0 = project::<0>(&global);
        let p1 = project::<1>(&global);
        let p2 = project::<2>(&global);
        let network = common::TestTransport::new();
        let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
        let mut storage0 = SessionKitStorage::uninit();
        let mut storage1 = SessionKitStorage::uninit();
        let mut storage2 = SessionKitStorage::uninit();
        let rv0 = storage0
            .init()
            .rendezvous(&mut slab0, network.clone())
            .unwrap();
        let rv1 = storage1
            .init()
            .rendezvous(&mut slab1, network.clone())
            .unwrap();
        let rv2 = storage2
            .init()
            .rendezvous(&mut slab2, network.clone())
            .unwrap();
        let sid = SessionId::new(9283);
        let mut a = rv0.enter(sid, &p0).unwrap();
        let mut b = rv1.enter(sid, &p1).unwrap();
        let mut c = rv2.enter(sid, &p2).unwrap();
        (async {
            for _ in 0..2 {
                a.send::<Prefix>(&()).await?;
                b.recv::<Prefix>().await?;
                for _ in 0..2 {
                    let [mut exchanges, mut ticks] = a.par()?;
                    async {
                        async {
                            for _ in 0..2 {
                                exchanges.send::<Work>(&()).await?;
                                exchanges.recv::<Ack>().await?;
                            }
                            Ok::<(), hibana::EndpointError>(())
                        };

                        async { (ticks.send::<Tick>(&())).await };

                        async {
                            for _ in 0..2 {
                                b.recv::<Work>().await?;
                                b.send::<Ack>(&()).await?;
                            }
                            Ok::<(), hibana::EndpointError>(())
                        };

                        async { (c.recv::<Tick>()).await };
                    }
                    .await?;
                }
            }
            Ok::<(), hibana::EndpointError>(())
        })
        .await
        .unwrap();
        assert!(network.queue_is_empty());
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn nested_parallel_delegation_reenters_while_the_first_send_waits()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan = g::Msg<235, Endpoint<'static, 3>>;
    type Read = g::Msg<236, u32>;
    type Value = g::Msg<237, u32>;
    let global = g::seq(
        g::send::<0, 1, Prefix>(),
        g::par(
            g::seq(
                g::send::<0, 1, Loan>(),
                g::seq(
                    g::send::<3, 2, Read>(),
                    g::seq(g::send::<2, 3, Value>(), g::send::<1, 0, Loan>()),
                ),
            )
            .roll(),
            g::send::<1, 0, Tick>(),
        )
        .roll(),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9285);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let mut db = rv0.enter(sid, &p3).unwrap();
    {
        (async {
            for _ in 0..2 {
                owner.send::<Prefix>(&()).await?;
                worker.recv::<Prefix>().await?;
                for visit in 0..2 {
                    let [mut loans, mut received_tick] = owner.par()?;
                    let [mut jobs, mut sent_tick] = worker.par()?;
                    if visit == 1 {
                        // I/O readiness only: the independent incoming Tick
                        // must complete while this outgoing loan is pending.
                        network.pause_send(0);
                    }
                    let (returned, (), (), (), ()) = async {
                        async {
                            for _ in 0..2 {
                                loans.send::<Loan>(db).await?;
                                db = loans.recv::<Loan>().await?;
                            }
                            Ok::<_, hibana::EndpointError>(db)
                        };

                        async {
                            received_tick.recv::<Tick>().await?;
                            if visit == 1 {
                                assert!(network.paused_send_is_waiting(0));
                                network.resume_send();
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            for _ in 0..2 {
                                let mut db = jobs.recv::<Loan>().await?;
                                db.send::<Read>(&7).await?;
                                assert_eq!(db.recv::<Value>().await?, 8);
                                jobs.send::<Loan>(db).await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async { (sent_tick.send::<Tick>(&())).await };

                        async {
                            for _ in 0..2 {
                                let value = service.recv::<Read>().await?;
                                service.send::<Value>(&(value + 1)).await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };
                    }
                    .await?;
                    db = returned;
                }
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn nested_parallel_children_keep_the_enclosing_reentry_origin()
-> core::result::Result<(), hibana::EndpointError> {
    type Notice = g::Msg<238, ()>;
    type TickAck = g::Msg<239, ()>;
    let global = g::seq(
        g::send::<1, 0, Prefix>(),
        g::par(
            g::par(
                g::seq(g::send::<0, 1, Work>(), g::send::<1, 0, Ack>()).roll(),
                g::send::<0, 2, Notice>(),
            )
            .roll(),
            g::seq(g::send::<1, 0, Tick>(), g::send::<0, 1, TickAck>()),
        )
        .roll(),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    let sid = SessionId::new(9286);
    let mut a = rv0.enter(sid, &p0).unwrap();
    let mut b = rv1.enter(sid, &p1).unwrap();
    let mut c = rv2.enter(sid, &p2).unwrap();
    {
        assert!(
            a.par::<2>().is_err(),
            "the incoming prefix must complete first"
        );
        (async {
            for _ in 0..2 {
                b.send::<Prefix>(&()).await?;
                a.recv::<Prefix>().await?;
                for _ in 0..2 {
                    let [mut a_work, mut a_tick] = a.par()?;
                    let [mut b_work, mut b_tick] = b.par()?;
                    async {
                        async {
                            for _ in 0..2 {
                                let [mut exchange, mut notice] = a_work.par()?;
                                async {
                                    async {
                                        for _ in 0..2 {
                                            exchange.send::<Work>(&()).await?;
                                            exchange.recv::<Ack>().await?;
                                        }
                                        Ok::<_, hibana::EndpointError>(())
                                    };

                                    async { (notice.send::<Notice>(&())).await };
                                }
                                .await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            a_tick.recv::<Tick>().await?;
                            a_tick.send::<TickAck>(&()).await
                        };

                        async {
                            for _ in 0..4 {
                                b_work.recv::<Work>().await?;
                                b_work.send::<Ack>(&()).await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            b_tick.send::<Tick>(&()).await?;
                            b_tick.recv::<TickAck>().await
                        };

                        async {
                            for _ in 0..2 {
                                c.recv::<Notice>().await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };
                    }
                    .await?;
                }
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn nested_parallel_resolver_keeps_its_pending_delegation_choice()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::{
        Endpoint,
        runtime::resolver::{DecisionArm, ResolverRef},
    };
    type Loan = g::Msg<235, Endpoint<'static, 3>>;
    type Read = g::Msg<236, u32>;
    type Value = g::Msg<237, u32>;
    type OtherLoan = g::Msg<240, Endpoint<'static, 3>>;
    type OtherRead = g::Msg<241, u32>;
    type OtherValue = g::Msg<242, u32>;
    let global = g::seq(
        g::send::<1, 0, Prefix>(),
        g::par(
            g::route(
                g::seq(
                    g::send::<0, 1, Loan>(),
                    g::seq(
                        g::send::<3, 2, Read>(),
                        g::seq(g::send::<2, 3, Value>(), g::send::<1, 0, Loan>()),
                    ),
                ),
                g::seq(
                    g::send::<0, 1, OtherLoan>(),
                    g::seq(
                        g::send::<3, 2, OtherRead>(),
                        g::seq(g::send::<2, 3, OtherValue>(), g::send::<1, 0, OtherLoan>()),
                    ),
                ),
            )
            .resolve::<417>()
            .roll(),
            g::send::<1, 0, Tick>(),
        )
        .roll(),
    )
    .roll();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let calls = core::cell::Cell::new(0usize);
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut storage0 = SessionKitStorage::uninit();
    let mut storage1 = SessionKitStorage::uninit();
    let mut storage2 = SessionKitStorage::uninit();
    let rv0 = storage0
        .init()
        .rendezvous(&mut slab0, network.clone())
        .unwrap();
    let rv1 = storage1
        .init()
        .rendezvous(&mut slab1, network.clone())
        .unwrap();
    let rv2 = storage2
        .init()
        .rendezvous(&mut slab2, network.clone())
        .unwrap();
    rv0.set_resolver(
        &p0,
        ResolverRef::<417>::decision_state(&calls, |calls| {
            calls.set(calls.get() + 1);
            Ok(DecisionArm::Left)
        }),
    )
    .unwrap();
    let sid = SessionId::new(9287);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let mut db = rv0.enter(sid, &p3).unwrap();
    {
        (async {
            for _ in 0..2 {
                worker.send::<Prefix>(&()).await?;
                owner.recv::<Prefix>().await?;
                for visit in 0..2 {
                    let [mut loans, mut received_tick] = owner.par()?;
                    let [mut jobs, mut sent_tick] = worker.par()?;
                    if visit == 1 {
                        network.pause_send(0);
                    }
                    let (returned, (), (), (), ()) = async {
                        async {
                            for _ in 0..2 {
                                loans.send::<Loan>(db).await?;
                                db = loans.recv::<Loan>().await?;
                            }
                            Ok::<_, hibana::EndpointError>(db)
                        };

                        async {
                            received_tick.recv::<Tick>().await?;
                            if visit == 1 {
                                assert!(network.paused_send_is_waiting(0));
                                network.resume_send();
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async {
                            for _ in 0..2 {
                                let branch = jobs.offer().await?;
                                assert_eq!(branch.label(), 235);
                                drop(branch);
                                let mut db = jobs.offer().await?.recv::<Loan>().await?;
                                db.send::<Read>(&7).await?;
                                assert_eq!(db.recv::<Value>().await?, 8);
                                jobs.send::<Loan>(db).await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };

                        async { (sent_tick.send::<Tick>(&())).await };

                        async {
                            for _ in 0..2 {
                                let branch = service.offer().await?;
                                assert_eq!(branch.label(), 236);
                                drop(branch);
                                let value = service.offer().await?.recv::<Read>().await?;
                                service.send::<Value>(&(value + 1)).await?;
                            }
                            Ok::<_, hibana::EndpointError>(())
                        };
                    }
                    .await?;
                    db = returned;
                }
            }
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
    };
    assert_eq!(
        calls.get(),
        8,
        "one decision per loan, including pending sends"
    );
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_received_endpoint_keeps_two_parallel_visits_distinct()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan = g::Msg<118, Endpoint<'static, 3>>;
    type Returned = g::Msg<119, Endpoint<'static, 3>>;
    type RequestA = g::Msg<120, ()>;
    type ReplyA = g::Msg<121, ()>;
    type RequestB = g::Msg<122, ()>;
    type ReplyB = g::Msg<123, ()>;
    type Tail = g::Msg<124, ()>;
    type TailReply = g::Msg<125, ()>;
    type Outside = g::Msg<126, ()>;
    type OutsideReply = g::Msg<127, ()>;
    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::par(
                g::seq(
                    g::par(
                        g::seq(g::send::<3, 2, RequestA>(), g::send::<2, 3, ReplyA>()),
                        g::seq(g::send::<3, 2, RequestB>(), g::send::<2, 3, ReplyB>()).roll(),
                    )
                    .roll(),
                    g::seq(g::send::<3, 2, Tail>(), g::send::<2, 3, TailReply>()),
                ),
                g::seq(g::send::<3, 2, Outside>(), g::send::<2, 3, OutsideReply>()),
            ),
            g::send::<1, 0, Returned>(),
        ),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let mut s0 = SessionKitStorage::uninit();
    let mut s1 = SessionKitStorage::uninit();
    let mut s2 = SessionKitStorage::uninit();
    let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    let sid = SessionId::new(9392);
    let mut owner = rv0.enter(sid, &p0).unwrap();
    let mut worker = rv1.enter(sid, &p1).unwrap();
    let mut service = rv2.enter(sid, &p2).unwrap();
    let db = rv0.enter(sid, &p3).unwrap();
    {
        (async {
            owner.send::<Loan>(db).await?;
            let mut db = worker.recv::<Loan>().await?;
            {
                let [mut flow, mut outside] = db.par()?;
                let [mut peer_flow, mut peer_outside] = service.par()?;
                // The second visit completes its other arm first. Keeping
                // the borrows distinguishes this cut from four repetitions
                // of that arm in the first visit.
                for order in [[0, 1, 1], [1, 1, 0]] {
                    let [mut first, mut repeated] = flow.par()?;
                    let [mut peer_first, mut peer_repeated] = peer_flow.par()?;
                    for part in order {
                        match part {
                            0 => {
                                async {
                                    async { (first.send::<RequestA>(&())).await };

                                    async { (peer_first.recv::<RequestA>()).await };
                                }
                                .await?;
                                async {
                                    async { (peer_first.send::<ReplyA>(&())).await };

                                    async { (first.recv::<ReplyA>()).await };
                                }
                                .await?;
                            }
                            1 => {
                                async {
                                    async { (repeated.send::<RequestB>(&())).await };

                                    async { (peer_repeated.recv::<RequestB>()).await };
                                }
                                .await?;
                                async {
                                    async { (peer_repeated.send::<ReplyB>(&())).await };

                                    async { (repeated.recv::<ReplyB>()).await };
                                }
                                .await?;
                            }
                            _ => unreachable!(),
                        }
                    }
                }
                async {
                    async { (flow.send::<Tail>(&())).await };
                    async { (peer_flow.recv::<Tail>()).await };
                }
                .await?;
                async {
                    async { (peer_flow.send::<TailReply>(&())).await };
                    async { (flow.recv::<TailReply>()).await };
                }
                .await?;
                async {
                    async { (outside.send::<Outside>(&())).await };
                    async { (peer_outside.recv::<Outside>()).await };
                }
                .await?;
                async {
                    async { (peer_outside.send::<OutsideReply>(&())).await };

                    async { (outside.recv::<OutsideReply>()).await };
                }
                .await?;
            }
            worker.send::<Returned>(db).await?;
            let _returned = owner.recv::<Returned>().await?;
            Ok::<_, hibana::EndpointError>(())
        })
        .await
        .unwrap();
    };
    assert!(network.queue_is_empty());

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn nested_parallel_delegation_preserves_a_child_when_its_parent_restarts_late()
-> core::result::Result<(), hibana::EndpointError> {
    use core::cell::Cell;
    use hibana::{
        Endpoint, EndpointError,
        runtime::resolver::{DecisionArm, ResolverRef},
    };
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type Notice = g::Msg<1, ()>;
    type Pulse = g::Msg<2, ()>;
    type Read = g::Msg<3, ()>;
    type Value = g::Msg<4, ()>;
    type Left = g::Msg<5, ()>;
    type LeftNotice = g::Msg<6, ()>;
    type LeftDone = g::Msg<7, ()>;
    type Continue = g::Msg<8, ()>;
    type Continued = g::Msg<9, ()>;
    type Right = g::Msg<10, ()>;
    type RightNotice = g::Msg<11, ()>;
    type Return<'r> = g::Msg<12, Endpoint<'r, 3>>;
    type OwnerRead = g::Msg<13, ()>;
    type OwnerValue = g::Msg<14, ()>;
    type Relend<'r> = g::Msg<15, Endpoint<'r, 3>>;
    type Finished<'r> = g::Msg<16, Endpoint<'r, 3>>;

    #[cfg(miri)]
    std::eprintln!("parallel-credit setup");
    // The worker holds role 3 at each parent entry. Its notice authorizes
    // the owner's participation; a notice sent by the owner could restart
    // that participant after Finished has permanently returned role 3.
    let global = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::par(
                g::par(g::send::<1, 0, Notice>(), g::send::<1, 0, Pulse>().roll()),
                g::seq(
                    g::send::<3, 2, Read>(),
                    g::seq(
                        g::send::<2, 3, Value>(),
                        g::route(
                            g::seq(
                                g::send::<3, 2, Left>(),
                                g::seq(
                                    g::send::<3, 0, LeftNotice>(),
                                    g::seq(
                                        g::send::<3, 2, LeftDone>(),
                                        g::seq(
                                            g::send::<0, 1, Continue>(),
                                            g::send::<1, 0, Continued>(),
                                        ),
                                    ),
                                ),
                            ),
                            g::seq(
                                g::send::<3, 2, Right>(),
                                g::seq(
                                    g::send::<3, 0, RightNotice>(),
                                    g::seq(
                                        g::send::<1, 0, Return>(),
                                        g::seq(
                                            g::seq(
                                                g::send::<3, 2, OwnerRead>(),
                                                g::send::<2, 3, OwnerValue>(),
                                            ),
                                            g::send::<0, 1, Relend>(),
                                        ),
                                    ),
                                ),
                            ),
                        )
                        .resolve::<0>(),
                    ),
                )
                .roll(),
            )
            .roll()
            .roll(),
            g::send::<1, 0, Finished>(),
        ),
    );
    assert_eq!(g::diagnose(&global), None);
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let p3 = project::<3>(&global);
    let cases = match std::env::var("HIBANA_PARALLEL_CREDIT_CASE") {
        Ok(value) => {
            let case: usize = value
                .parse()
                .expect("parallel credit case must be an integer");
            assert!(case < 16, "parallel credit case must be in 0..16");
            case..case + 1
        }
        Err(std::env::VarError::NotPresent) => 0..16,
        Err(std::env::VarError::NotUnicode(_)) => panic!("parallel credit case must be Unicode"),
    };
    for right_visit in 0..8 {
        for reverse in [false, true] {
            let case = right_visit * 2 + usize::from(reverse);
            if !cases.contains(&case) {
                continue;
            }
            #[cfg(miri)]
            std::eprintln!("parallel-credit start: right_visit={right_visit} reverse={reverse}");
            let network = common::TestTransport::new();
            let arm = Cell::new(DecisionArm::Left);
            let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
            let mut s0 = SessionKitStorage::uninit();
            let mut s1 = SessionKitStorage::uninit();
            let mut s2 = SessionKitStorage::uninit();
            let rv0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
            let rv1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
            let rv2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
            rv1.set_resolver(
                &p1,
                ResolverRef::<0>::decision_state(&arm, |arm| Ok(arm.get())),
            )
            .unwrap();
            let sid = SessionId::new(9409);
            let mut owner = rv0.enter(sid, &p0).unwrap();
            let db = rv0.enter(sid, &p3).unwrap();
            let mut worker = rv1.enter(sid, &p1).unwrap();
            let mut service = rv2.enter(sid, &p2).unwrap();
            let owner_run = async {
                owner.send::<Loan>(db).await?;
                for _ in 0..2 {
                    let [mut notice, mut pulses, mut coordination] = owner.par()?;
                    for _ in 0..2 {
                        async {
                            async {
                                hibana_runtime::yield_now().await;
                                hibana_runtime::yield_now().await;
                                notice.recv::<Notice>().await
                            };
                            async {
                                for _ in 0..2 {
                                    pulses.recv::<Pulse>().await?;
                                }
                                Ok::<_, EndpointError>(())
                            };
                            async {
                                for _ in 0..2 {
                                    let branch = coordination.offer().await?;
                                    match branch.label() {
                                        6 => {
                                            branch.recv::<LeftNotice>().await?;
                                            coordination.send::<Continue>(&()).await?;
                                            coordination.recv::<Continued>().await?;
                                        }
                                        11 => {
                                            branch.recv::<RightNotice>().await?;
                                            let mut db = coordination.recv::<Return>().await?;
                                            db.send::<OwnerRead>(&()).await?;
                                            db.recv::<OwnerValue>().await?;
                                            coordination.send::<Relend>(db).await?;
                                        }
                                        label => panic!("unexpected owner branch {label}"),
                                    }
                                }
                                Ok::<_, EndpointError>(())
                            };
                            Ok(())
                        }
                        .await?;
                    }
                }
                let _db = owner.recv::<Finished>().await?;
                Ok::<_, EndpointError>(())
            };
            let worker_run = async {
                let mut db = worker.recv::<Loan>().await?;
                for outer in 0..2 {
                    let [mut notice, mut pulses, mut coordination] = worker.par()?;
                    for inner in 0..2 {
                        let (_, _, returned) = async {
                            async { notice.send::<Notice>(&()).await };
                            async {
                                for _ in 0..2 {
                                    hibana_runtime::yield_now().await;
                                    pulses.send::<Pulse>(&()).await?;
                                }
                                Ok::<_, EndpointError>(())
                            };
                            async {
                                let mut db = db;
                                for visit in 0..2 {
                                    db.send::<Read>(&()).await?;
                                    db.recv::<Value>().await?;
                                    arm.set(if outer * 4 + inner * 2 + visit == right_visit {
                                        DecisionArm::Right
                                    } else {
                                        DecisionArm::Left
                                    });
                                    let branch = db.offer().await?;
                                    match branch.label() {
                                        5 => {
                                            branch.send::<Left>(&()).await?;
                                            db.send::<LeftNotice>(&()).await?;
                                            db.send::<LeftDone>(&()).await?;
                                            coordination.recv::<Continue>().await?;
                                            coordination.send::<Continued>(&()).await?;
                                        }
                                        10 => {
                                            branch.send::<Right>(&()).await?;
                                            db.send::<RightNotice>(&()).await?;
                                            coordination.send::<Return>(db).await?;
                                            db = coordination.recv::<Relend>().await?;
                                        }
                                        label => panic!("unexpected worker branch {label}"),
                                    }
                                }
                                Ok::<_, EndpointError>(db)
                            };
                        }
                        .await?;
                        db = returned;
                    }
                }
                worker.send::<Finished>(db).await?;
                Ok::<_, EndpointError>(())
            };
            let service_run = async {
                for _ in 0..8 {
                    service.recv::<Read>().await?;
                    service.send::<Value>(&()).await?;
                    let branch = service.offer().await?;
                    match branch.label() {
                        5 => {
                            branch.recv::<Left>().await?;
                            service.recv::<LeftDone>().await?;
                        }
                        10 => {
                            branch.recv::<Right>().await?;
                            service.recv::<OwnerRead>().await?;
                            service.send::<OwnerValue>(&()).await?;
                        }
                        label => panic!("unexpected service branch {label}"),
                    }
                }
                Ok::<_, EndpointError>(())
            };
            if reverse {
                async {
                    async { service_run.await };
                    async { worker_run.await };
                    async { owner_run.await };
                    Ok(())
                }
                .await?;
            } else {
                async {
                    async { owner_run.await };
                    async { worker_run.await };
                    async { service_run.await };
                    Ok(())
                }
                .await?;
            }
            assert!(network.queue_is_empty());
            #[cfg(miri)]
            std::eprintln!("parallel-credit complete: right_visit={right_visit} reverse={reverse}");
        }
    }
    Ok(())
}
#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_foreign_sequential_suffix_preserves_the_local_parallel_width()
-> Result<(), hibana::EndpointError> {
    type Reply = g::Msg<0, ()>;
    type First = g::Msg<1, ()>;
    type Second = g::Msg<2, ()>;
    type Forward = g::Msg<3, ()>;
    let global = g::par(
        g::send::<0, 1, Reply>(),
        g::seq(
            g::par(g::send::<0, 1, First>(), g::send::<0, 1, Second>()),
            g::send::<1, 2, Forward>(),
        ),
    );
    assert_eq!(g::diagnose(&global), None);
    let (p0, p1, p2) = (
        project::<0>(&global),
        project::<1>(&global),
        project::<2>(&global),
    );
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let (mut s0, mut s1, mut s2) = (
        SessionKitStorage::uninit(),
        SessionKitStorage::uninit(),
        SessionKitStorage::uninit(),
    );
    let r0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let r1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let r2 = s2.init().rendezvous(&mut slab2, network).unwrap();
    let session = SessionId::new(12000);
    let mut sender = r0.enter(session, &p0).unwrap();
    let mut receiver = r1.enter(session, &p1).unwrap();
    let mut sink = r2.enter(session, &p2).unwrap();
    async {
        // The suffix has no operation in this logical view.
        let [mut reply, mut first, mut second] = sender.par()?;
        async {
            reply.send::<Reply>(&()).await?;
        };
        async {
            first.send::<First>(&()).await?;
        };
        async {
            second.send::<Second>(&()).await?;
        };
    };
    async {
        let [mut reply, mut work] = receiver.par()?;
        async {
            reply.recv::<Reply>().await?;
        };
        async {
            async {
                let [mut first, mut second] = work.par()?;
                async {
                    first.recv::<First>().await?;
                };
                async {
                    second.recv::<Second>().await?;
                };
                Ok::<(), hibana::EndpointError>(())
            }
            .await?;
            work.send::<Forward>(&()).await?;
        };
    };
    async {
        sink.recv::<Forward>().await?;
    };
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_local_sequential_suffix_cannot_be_flattened_into_its_parallel_prefix()
-> Result<(), hibana::EndpointError> {
    type Reply = g::Msg<0, ()>;
    type First = g::Msg<1, ()>;
    type Second = g::Msg<2, ()>;
    type Tail = g::Msg<3, ()>;
    let global = g::par(
        g::send::<0, 1, Reply>(),
        g::seq(
            g::par(g::send::<0, 1, First>(), g::send::<0, 1, Second>()),
            g::send::<0, 1, Tail>(),
        ),
    );
    let (p0, p1) = (project::<0>(&global), project::<1>(&global));
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1] = [[0; 32 * 1024]; 2];
    let (mut s0, mut s1) = (SessionKitStorage::uninit(), SessionKitStorage::uninit());
    let r0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let r1 = s1.init().rendezvous(&mut slab1, network).unwrap();
    let sid = SessionId::new(12001);
    let mut sender = r0.enter(sid, &p0).unwrap();
    let mut receiver = r1.enter(sid, &p1).unwrap();
    assert!(sender.par::<3>().is_err());
    async {
        let [mut reply, mut work] = sender.par()?;
        async {
            reply.send::<Reply>(&()).await?;
        };
        async {
            async {
                let [mut first, mut second] = work.par()?;
                async {
                    first.send::<First>(&()).await?;
                };
                async {
                    second.send::<Second>(&()).await?;
                };
                Ok::<(), hibana::EndpointError>(())
            }
            .await?;
            work.send::<Tail>(&()).await?;
        };
    };
    async {
        let [mut reply, mut work] = receiver.par()?;
        async {
            reply.recv::<Reply>().await?;
        };
        async {
            async {
                let [mut first, mut second] = work.par()?;
                async {
                    first.recv::<First>().await?;
                };
                async {
                    second.recv::<Second>().await?;
                };
                Ok::<(), hibana::EndpointError>(())
            }
            .await?;
            work.recv::<Tail>().await?;
        };
    };
    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn a_resource_receive_for_its_future_holder_is_unavailable_before_the_loan()
-> Result<(), hibana::EndpointError> {
    use hibana::Endpoint;
    type Loan<'r> = g::Msg<0, Endpoint<'r, 3>>;
    type Read = g::Msg<1, ()>;
    type Value = g::Msg<2, ()>;
    type Returned<'r> = g::Msg<3, Endpoint<'r, 3>>;
    let source = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::send::<3, 2, Read>(),
            g::seq(g::send::<2, 3, Value>(), g::send::<1, 0, Returned>()),
        ),
    );
    let (p0, p1, p2, p3) = (
        project::<0>(&source),
        project::<1>(&source),
        project::<2>(&source),
        project::<3>(&source),
    );
    let network = common::TestTransport::new();
    let [mut slab0, mut slab1, mut slab2] = [[0; 32 * 1024]; 3];
    let (mut s0, mut s1, mut s2) = (
        SessionKitStorage::uninit(),
        SessionKitStorage::uninit(),
        SessionKitStorage::uninit(),
    );
    let r0 = s0.init().rendezvous(&mut slab0, network.clone()).unwrap();
    let r1 = s1.init().rendezvous(&mut slab1, network.clone()).unwrap();
    let r2 = s2.init().rendezvous(&mut slab2, network.clone()).unwrap();
    let session = SessionId::new(12002);
    let mut owner = r0.enter(session, &p0).unwrap();
    let mut resource = r0.enter(session, &p3).unwrap();
    let mut worker = r1.enter(session, &p1).unwrap();
    let mut service = r2.enter(session, &p2).unwrap();
    let error = resource.recv::<Value>().await.unwrap_err();
    assert!(
        error.is_unavailable(),
        "future holder's receive faulted the current owner: {error:?}"
    );
    assert!(network.queue_is_empty());
    async {
        owner.send::<Loan>(resource).await?;
        let mut resource = owner.recv::<Returned>().await?;
        assert!(resource.recv::<Value>().await.unwrap_err().is_unavailable());
        assert!(
            !resource
                .recv::<g::Msg<99, ()>>()
                .await
                .unwrap_err()
                .is_unavailable()
        );
        assert!(network.queue_is_empty());
    };
    async {
        let mut resource = worker.recv::<Loan>().await?;
        resource.send::<Read>(&()).await?;
        resource.recv::<Value>().await?;
        worker.send::<Returned>(resource).await?;
    };
    async {
        service.recv::<Read>().await?;
        service.send::<Value>(&()).await?;
    };
    Ok(())
}
