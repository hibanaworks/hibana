mod common;
#[path = "offer_branch_recv_evidence/scoped_action.rs"]
mod scoped_action;

use core::future::Future;
use core::task::{Context, Poll, Waker};
use hibana::{
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        resolver::{DecisionArm, ResolverRef},
        tap::{self, TapEvent},
    },
};
use scoped_action::ScopedAction;
use std::cell::Cell;

fn poll_once<F: Future>(future: F) -> Poll<F::Output> {
    core::pin::pin!(future).poll(&mut Context::from_waker(Waker::noop()))
}

fn check(offered: bool, repoll: bool, complete: bool) {
    type Main = Msg<101, ()>;
    type Side = Msg<102, ()>;
    type Other = Msg<103, ()>;
    let global = g::par(
        g::route(g::send::<0, 1, Main>(), g::send::<0, 1, Other>()).resolve::<123>(),
        g::send::<0, 1, Side>(),
    );
    let sender = project::<0>(&global);
    let receiver = project::<1>(&global);
    let network = common::TestTransport::new();
    let action = ScopedAction::default();
    let fired = Cell::new(0);
    let observer = |row: TapEvent| {
        if row.id() == tap::SEND_POLL {
            action.fire();
        }
    };
    let mut slab = vec![0; 128 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let kit = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    kit.observe(&observer);
    kit.set_resolver(
        &sender,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let mut endpoint = kit.enter(SessionId::new(201), &sender).unwrap();
    let mut peer = kit.enter(SessionId::new(201), &receiver).unwrap();
    let [mut main, mut side] = endpoint.par().unwrap();
    if complete {
        assert!(matches!(
            poll_once(side.send::<Side>(&())),
            Poll::Ready(Ok(()))
        ));
    }
    let mut sending: core::pin::Pin<Box<dyn Future<Output = _> + '_>> = if offered {
        let Poll::Ready(Ok(branch)) = poll_once(main.offer()) else {
            panic!("expected send branch");
        };
        Box::pin(branch.send::<Main>(&()))
    } else {
        Box::pin(main.send::<Main>(&()))
    };
    let mut cx = Context::from_waker(Waker::noop());
    if repoll {
        network.pause_send(0);
        assert!(sending.as_mut().poll(&mut cx).is_pending());
        assert!(network.paused_send_is_waiting(0));
        network.resume_send();
    }
    let result = action.during(
        || {
            fired.set(fired.get() + 1);
            drop(side);
        },
        || sending.as_mut().poll(&mut cx),
    );
    assert_eq!(fired.get(), 1);
    if complete {
        assert!(matches!(result, Poll::Ready(Ok(()))), "{result:?}");
        let [mut peer_main, mut peer_side] = peer.par().unwrap();
        assert!(matches!(
            poll_once(peer_side.recv::<Side>()),
            Poll::Ready(Ok(()))
        ));
        assert!(matches!(
            poll_once(peer_main.recv::<Main>()),
            Poll::Ready(Ok(()))
        ));
        assert!(network.queue_is_empty());
    } else {
        let Poll::Ready(Err(error)) = result else {
            panic!("expected session fault: {result:?}");
        };
        assert!(
            format!("{error:?}").contains("EndpointDropped"),
            "{error:?}"
        );
        assert!(
            network.queue_is_empty(),
            "transport accepted a frame after the sibling was retired"
        );
    }
}

#[test]
fn direct_first() {
    check(false, false, false);
}
#[test]
fn direct_repoll() {
    check(false, true, false);
}
#[test]
fn branch_first() {
    check(true, false, false);
}
#[test]
fn branch_repoll() {
    check(true, true, false);
}
#[test]
fn completed_direct_first() {
    check(false, false, true);
}
#[test]
fn completed_direct_repoll() {
    check(false, true, true);
}
#[test]
fn completed_branch_first() {
    check(true, false, true);
}
#[test]
fn completed_branch_repoll() {
    check(true, true, true);
}

fn notification_unwind(after_transport: bool, prior_pending: bool) {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    type Message = Msg<56, u32>;
    let global = g::send::<0, 1, Message>();
    let sender = project::<0>(&global);
    let receiver = project::<1>(&global);
    let network = common::TestTransport::new();
    let trigger = Cell::new(false);
    let observer = |row: TapEvent| {
        let id = if after_transport {
            tap::ENDPOINT_SEND
        } else {
            tap::SEND_POLL
        };
        if row.id() == id && trigger.replace(false) {
            panic!("observer unwind");
        }
    };
    let mut slab = [0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    rv.observe(&observer);
    let mut a = rv.enter(SessionId::new(9472), &sender).unwrap();
    let mut b = rv.enter(SessionId::new(9472), &receiver).unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    let mut send = Box::pin(a.send::<Message>(&29));
    if prior_pending {
        network.pause_send(0);
        assert!(send.as_mut().poll(&mut cx).is_pending());
        network.resume_send();
    }
    trigger.set(true);
    let caught = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll(&mut cx)));
    assert_eq!(
        caught.unwrap_err().downcast_ref::<&str>(),
        Some(&"observer unwind")
    );
    assert_eq!(network.queue_is_empty(), !after_transport);
    let result = send.as_mut().poll(&mut cx);
    if after_transport {
        let Poll::Ready(Err(e)) = result else {
            panic!("expected fault after acceptance")
        };
        assert!(format!("{e:?}").contains("TransportClosed"));
        drop(send);
        assert!(matches!(
            poll_once(a.send::<Message>(&29)),
            Poll::Ready(Err(_))
        ));
        assert_eq!(network.queued_frame(1).1, 29u32.to_be_bytes());
    } else {
        assert!(matches!(result, Poll::Ready(Ok(()))));
        drop(send);
        assert!(matches!(
            poll_once(b.recv::<Message>()),
            Poll::Ready(Ok(29))
        ));
        assert!(network.queue_is_empty());
    }
}

#[test]
fn first_poll_observer_unwind() {
    notification_unwind(false, false);
}
#[test]
fn pending_poll_observer_unwind() {
    notification_unwind(false, true);
}
#[test]
fn accepted_observer_unwind() {
    notification_unwind(true, false);
}
#[test]
fn accepted_prior_pending_observer_unwind() {
    notification_unwind(true, true);
}
