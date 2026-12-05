use super::*;
use core::{
    future::{Future, poll_fn},
    pin::pin,
    task::Poll,
};
use hibana::g::Message;
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Wake, Waker},
};

#[derive(Default)]
struct WakeCount(AtomicUsize);

impl Wake for WakeCount {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

type Data = Msg<1, u32>;
type Stop = Msg<2, ()>;
type Permit = Msg<3, ()>;
type Ack = Msg<4, ()>;
type Close = Msg<5, ()>;
type Next = Msg<6, ()>;
type Reply = Msg<7, ()>;

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn closed_request_branches_do_not_park_an_arrived_ordinary_frame()
-> core::result::Result<(), hibana::EndpointError> {
    let front = g::seq(g::send::<1, 2, Permit>(), g::send::<2, 1, Ack>());
    let back = g::seq(g::send::<1, 2, Next>(), g::send::<2, 1, Reply>());
    let front_closed = g::send::<1, 2, Stop>();
    let back_closed = g::send::<1, 2, Close>();
    let global = g::seq(
        g::par(
            g::route(g::seq(front.roll(), front_closed), front_closed),
            g::route(g::seq(back.roll(), back_closed), back_closed),
        ),
        g::send::<0, 1, Data>(),
    );
    let (source, receiver, store) = (
        project::<0>(&global),
        project::<1>(&global),
        project::<2>(&global),
    );
    let mut bytes = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut bytes, common::TestTransport::new())
        .unwrap();
    let sid = SessionId::new(40);
    let mut a = rv.enter(sid, &source).unwrap();
    let mut b = rv.enter(sid, &receiver).unwrap();
    let mut c = rv.enter(sid, &store).unwrap();
    b.send::<Permit>(&()).await?;
    c.recv::<Permit>().await?;
    c.send::<Ack>(&()).await?;
    b.recv::<Ack>().await?;
    b.send::<Stop>(&()).await?;
    c.recv::<Stop>().await?;
    b.send::<Close>(&()).await?;
    c.recv::<Close>().await?;
    {
        let mut wait = pin!(b.offer());
        let counter = Arc::new(WakeCount::default());
        let waker = Waker::from(counter.clone());
        let mut cx = Context::from_waker(&waker);
        assert!(wait.as_mut().poll(&mut cx).is_pending());
        a.send::<Data>(&37).await?;
        assert!(counter.0.load(Ordering::Relaxed) > 0);
        let Poll::Ready(branch) = wait.as_mut().poll(&mut cx) else {
            panic!("both request branches are closed and the ordinary frame has arrived");
        };
        assert_eq!(branch?.recv::<Data>().await?, 37);
    }
    Ok(())
}

fn parallel_input_program<const ROLE: u8>() -> RoleProgram<ROLE> {
    let input = g::par(
        g::send::<0, 1, Data>(),
        g::route(
            g::send::<2, 1, Stop>(),
            g::seq(g::send::<2, 1, Permit>(), g::send::<1, 2, Ack>()),
        ),
    );
    let work = g::route(
        g::send::<0, 1, Close>(),
        g::seq(g::send::<0, 1, Next>(), g::send::<1, 0, Reply>()),
    );
    project(&g::seq(input, work).roll())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn normal_parallel_input_is_not_route_evidence_on_roll_reentry()
-> core::result::Result<(), hibana::EndpointError> {
    // In-memory I/O uses the same closed Driver under native tests and Miri.
    {
        let p0 = parallel_input_program::<0>();
        let p1 = parallel_input_program::<1>();
        let p2 = parallel_input_program::<2>();
        let mut bytes = [0; 64 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let rv = storage
            .init()
            .rendezvous(&mut bytes, common::TestTransport::new())
            .unwrap();
        let mut a = rv.enter(SessionId::new(37), &p0).unwrap();
        let mut b = rv.enter(SessionId::new(37), &p1).unwrap();
        let mut c = rv.enter(SessionId::new(37), &p2).unwrap();
        for round in 0..4u32 {
            {
                let mut offer = pin!(b.offer());
                for _ in 0..round % 2 {
                    poll_fn(|cx| {
                        assert!(matches!(offer.as_mut().poll(cx), Poll::Pending));
                        Poll::Ready(())
                    })
                    .await;
                }
                a.send::<Data>(&round).await.unwrap();
                let preview = offer.as_mut().await.unwrap();
                assert_eq!(preview.label(), Data::LOGICAL_LABEL);
                drop(preview);
            }
            {
                let mut permit = pin!(b.recv::<Permit>());
                let wakes = Arc::new(WakeCount::default());
                let waker = Waker::from(wakes.clone());
                let mut observed_cx = Context::from_waker(&waker);
                assert!(permit.as_mut().poll(&mut observed_cx).is_pending());
                assert_eq!(
                    wakes.0.load(Ordering::Relaxed),
                    0,
                    "ordinary input alone cannot make a route preview runnable"
                );
                for _ in 0..4 {
                    poll_fn(|cx| {
                        match permit.as_mut().poll(cx) {
                            Poll::Pending => {}
                            Poll::Ready(Err(error)) => panic!("round {round}: {error:?}"),
                            Poll::Ready(Ok(())) => {
                                panic!("round {round}: ordinary input authorized Permit")
                            }
                        }
                        Poll::Ready(())
                    })
                    .await;
                }
                assert!(
                    crate::in_process::timeout(
                        std::time::Duration::from_millis(1),
                        permit.as_mut()
                    )
                    .await
                    .is_err(),
                    "ordinary input does not authorize an unrelated route receive"
                );
                async {
                    async { permit.as_mut().await };

                    async {
                        crate::in_process::sleep(std::time::Duration::from_millis(1)).await;
                        c.send::<Permit>(&()).await
                    };
                }
                .await
                .unwrap();
            }
            b.send::<Ack>(&()).await.unwrap();
            c.recv::<Ack>().await.unwrap();
            assert_eq!(b.recv::<Data>().await.unwrap(), round);
            a.send::<Next>(&()).await.unwrap();
            b.recv::<Next>().await.unwrap();
            b.send::<Reply>(&()).await.unwrap();
            a.recv::<Reply>().await.unwrap();
        }
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn completed_other_lane_preserves_fresh_ordinary_input()
-> core::result::Result<(), hibana::EndpointError> {
    {
        type Last = Msg<8, ()>;
        type ClosedLast = Msg<9, ()>;
        type Independent = Msg<10, ()>;
        type OtherIndependent = Msg<11, ()>;
        type IndependentAck = Msg<12, ()>;
        let input = g::par(
            g::send::<0, 1, Data>(),
            g::route(
                g::send::<2, 1, Stop>(),
                g::seq(g::send::<2, 1, Permit>(), g::send::<1, 2, Ack>()),
            ),
        );
        let work = g::route(
            g::seq(g::send::<0, 1, Close>(), g::send::<1, 2, ClosedLast>()),
            g::seq(
                g::send::<0, 1, Next>(),
                g::par(g::send::<1, 0, Reply>(), g::send::<1, 2, Last>()),
            ),
        );
        let independent = g::seq(
            g::route(
                g::send::<3, 1, Independent>(),
                g::send::<3, 1, OtherIndependent>(),
            ),
            g::send::<1, 3, IndependentAck>(),
        )
        .roll();
        let global = g::par(g::seq(input, work).roll(), independent);
        let p0: RoleProgram<0> = project(&global);
        let p1: RoleProgram<1> = project(&global);
        let p2: RoleProgram<2> = project(&global);
        let p3: RoleProgram<3> = project(&global);
        let mut bytes = [0; 64 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let rv = storage
            .init()
            .rendezvous(&mut bytes, common::TestTransport::new())
            .unwrap();
        let mut a = rv.enter(SessionId::new(38), &p0).unwrap();
        let mut b = rv.enter(SessionId::new(38), &p1).unwrap();
        let mut c = rv.enter(SessionId::new(38), &p2).unwrap();
        let mut d = rv.enter(SessionId::new(38), &p3).unwrap();
        a.send::<Data>(&0).await.unwrap();
        for round in 0..4u32 {
            c.send::<Permit>(&()).await.unwrap();
            b.offer().await.unwrap().recv::<Permit>().await.unwrap();
            b.send::<Ack>(&()).await.unwrap();
            c.recv::<Ack>().await.unwrap();
            assert_eq!(b.recv::<Data>().await.unwrap(), round);
            a.send::<Next>(&()).await.unwrap();
            b.recv::<Next>().await.unwrap();
            b.send::<Reply>(&()).await.unwrap();
            a.recv::<Reply>().await.unwrap();
            // Refresh all route candidates while this visit is still incomplete.
            d.send::<Independent>(&()).await.unwrap();
            b.offer()
                .await
                .unwrap()
                .recv::<Independent>()
                .await
                .unwrap();
            b.send::<IndependentAck>(&()).await.unwrap();
            d.recv::<IndependentAck>().await.unwrap();
            // The producer's local visit is complete while the receiver still has
            // one send on another lane. Its next ordinary input can arrive now.
            a.send::<Data>(&(round + 1)).await.unwrap();
            b.send::<Last>(&()).await.unwrap();
            c.recv::<Last>().await.unwrap();
            {
                let mut offer = pin!(b.offer());
                let preview = offer.as_mut().await.unwrap();
                assert_eq!(preview.label(), Data::LOGICAL_LABEL);
                drop(preview);
            }
            {
                let mut other = pin!(b.recv::<OtherIndependent>());
                poll_fn(|cx| {
                    match other.as_mut().poll(cx) {
                        Poll::Pending => {}
                        Poll::Ready(Err(error)) => {
                            panic!("round {round}: ordinary input returned {error:?}")
                        }
                        Poll::Ready(Ok(())) => {
                            panic!("round {round}: ordinary input authorized OtherIndependent")
                        }
                    }
                    Poll::Ready(())
                })
                .await;
                assert!(
                    crate::in_process::timeout(std::time::Duration::from_millis(1), other.as_mut())
                        .await
                        .is_err()
                );
                async {
                    async { other.as_mut().await };

                    async {
                        crate::in_process::sleep(std::time::Duration::from_millis(1)).await;
                        d.send::<OtherIndependent>(&()).await
                    };
                }
                .await
                .unwrap();
            }
            b.send::<IndependentAck>(&()).await.unwrap();
            d.recv::<IndependentAck>().await.unwrap();
        }
        assert_eq!(b.recv::<Data>().await.unwrap(), 4);
    };

    Ok(())
}

#[hibana_runtime::main(crate::in_process::InProcess::default())]
#[test]
async fn ordinary_input_does_not_suspend_an_independent_local_resolver()
-> core::result::Result<(), hibana::EndpointError> {
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};

    {
        let global = g::par(
            g::send::<0, 1, Data>(),
            g::route(g::send::<1, 2, Permit>(), g::send::<1, 2, Stop>()).resolve::<21>(),
        )
        .roll();
        let p0 = project::<0>(&global);
        let p1 = project::<1>(&global);
        let p2 = project::<2>(&global);
        let mut bytes = [0; 64 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let rv = storage
            .init()
            .rendezvous(&mut bytes, common::TestTransport::new())
            .unwrap();
        rv.set_resolver(
            &p1,
            ResolverRef::<21>::decision_state(&(), |_| Ok(DecisionArm::Left)),
        )
        .unwrap();
        let mut a = rv.enter(SessionId::new(39), &p0).unwrap();
        let mut b = rv.enter(SessionId::new(39), &p1).unwrap();
        let mut c = rv.enter(SessionId::new(39), &p2).unwrap();
        for round in 0..4u32 {
            a.send::<Data>(&round).await.unwrap();
            (async { b.offer().await?.send::<Permit>(&()).await })
                .await
                .unwrap();
            c.recv::<Permit>().await.unwrap();
            assert_eq!(b.recv::<Data>().await.unwrap(), round);
        }
    };

    Ok(())
}
