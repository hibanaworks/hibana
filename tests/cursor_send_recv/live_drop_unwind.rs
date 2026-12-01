//! Public API witnesses: external unwind is not a constructor unwind.
use crate::common::{TestRx, TestTransport, TestTx};
use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use hibana::{
    Endpoint,
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        transport::{
            EndpointBinding, Outgoing, PortOpen, ReceivedFrame, Transport, TransportError,
        },
    },
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

#[derive(Default)]
struct Counts {
    wakes: Cell<usize>,
    requeues: Cell<usize>,
    cancels: Cell<usize>,
    abort: Cell<bool>,
}
struct Probe {
    network: TestTransport,
    counts: Rc<Counts>,
}
impl Transport for Probe {
    const NOTIFY_RECV_RESOLUTION: bool = true;
    type Tx<'a> = TestTx;
    type Rx<'a> = TestRx<'a>;
    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        self.network.open(port)
    }
    fn initial_endpoint_binding(&self, session: SessionId, role: u8) -> Option<&EndpointBinding> {
        self.network.initial_endpoint_binding(session, role)
    }
    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        outgoing: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.network.poll_send(tx, outgoing, cx)
    }
    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Self::Rx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        self.network.poll_recv(rx, cx)
    }
    fn cancel_send(&self, tx: &mut Self::Tx<'_>) {
        if std::thread::panicking() {
            self.counts.cancels.set(self.counts.cancels.get() + 1);
        }
        self.network.cancel_send(tx)
    }
    fn requeue<'a>(&self, rx: &mut Self::Rx<'a>) -> Result<(), TransportError> {
        if std::thread::panicking() {
            self.counts.requeues.set(self.counts.requeues.get() + 1);
        }
        self.network.requeue(rx)
    }
    fn wake_resolved_receivers(&self) {
        if std::thread::panicking() {
            self.counts.wakes.set(self.counts.wakes.get() + 1);
            if self.counts.abort.replace(false) {
                panic!("second panic from live-drop notification");
            }
        }
    }
}
fn ready<F: Future>(f: F) -> F::Output {
    match pin!(f)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("fixture expected Ready"),
    }
}
fn check_panic<T>(v: std::thread::Result<T>) {
    assert!(matches!(v,Err(e) if e.downcast_ref::<&str>()==Some(&"external user panic")));
}
#[derive(Clone, Copy, Debug)]
enum Kind {
    Recv,
    Offer,
    Preview,
    Send,
}
fn live_drop(kind: Kind, abort: bool) {
    type Message = Msg<220, u32>;
    let global = g::send::<0, 1, Message>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let counts = Rc::new(Counts::default());
    let mut slab = [0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Probe {
                network: network.clone(),
                counts: counts.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(9350);
    let mut a = rv.enter(sid, &p0).unwrap();
    let mut b = rv.enter(sid, &p1).unwrap();
    if matches!(kind, Kind::Send) {
        network.pause_send(0);
        check_panic(catch_unwind(AssertUnwindSafe(|| {
            let payload = 17;
            let mut send = pin!(a.send::<Message>(&payload));
            assert!(
                send.as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            );
            assert!(network.paused_send_is_waiting(0));
            counts.abort.set(abort);
            panic!("external user panic");
        })));
        assert_eq!(counts.cancels.get(), 1);
        assert!(network.queue_is_empty());
        network.resume_send();
        ready(a.send::<Message>(&29)).unwrap();
    } else {
        ready(a.send::<Message>(&29)).unwrap();
        check_panic(catch_unwind(AssertUnwindSafe(|| match kind {
            Kind::Recv => {
                let _f = b.recv::<Message>();
                counts.abort.set(abort);
                panic!("external user panic");
            }
            Kind::Offer => {
                let _f = b.offer();
                counts.abort.set(abort);
                panic!("external user panic");
            }
            Kind::Preview => {
                let _branch = ready(b.offer()).unwrap();
                assert!(network.queue_is_empty());
                counts.abort.set(abort);
                panic!("external user panic");
            }
            Kind::Send => unreachable!(),
        })));
        assert_eq!(
            counts.requeues.get(),
            usize::from(matches!(kind, Kind::Preview))
        );
    }
    assert_eq!(ready(b.recv::<Message>()).unwrap(), 29);
    assert!(network.queue_is_empty());
    eprintln!(
        "{kind:?}: unwind wakes={}, cancels={}, requeues={}",
        counts.wakes.get(),
        counts.cancels.get(),
        counts.requeues.get()
    );
    assert!(counts.wakes.get() > 0);
}
#[test]
fn external_unwind_recv() {
    live_drop(Kind::Recv, false);
}
#[test]
fn external_unwind_offer() {
    live_drop(Kind::Offer, false);
}
#[test]
fn external_unwind_preview() {
    live_drop(Kind::Preview, false);
}
#[test]
fn external_unwind_send() {
    live_drop(Kind::Send, false);
}

#[test]
fn external_unwind_owned_send() {
    type Loan<'r> = Msg<1, Endpoint<'r, 2>>;
    type Work = Msg<2, u32>;
    let global = g::seq(g::send::<0, 1, Loan>(), g::send::<2, 1, Work>());
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = TestTransport::new();
    let counts = Rc::new(Counts::default());
    let mut slab = [0; 96 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Probe {
                network: network.clone(),
                counts: counts.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(9351);
    let mut a = rv.enter(sid, &p0).unwrap();
    let mut b = rv.enter(sid, &p1).unwrap();
    let resource = rv.enter(sid, &p2).unwrap();
    network.pause_send(0);
    check_panic(catch_unwind(AssertUnwindSafe(|| {
        let mut send = pin!(a.send::<Loan>(resource));
        assert!(
            send.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert!(network.paused_send_is_waiting(0));
        panic!("external user panic");
    })));
    assert_eq!(counts.cancels.get(), 1);
    assert!(network.queue_is_empty());
    network.resume_send();
    let mut recv = pin!(b.recv::<Loan>());
    let outcome = recv.as_mut().poll(&mut Context::from_waker(Waker::noop()));
    assert!(
        matches!(outcome, Poll::Ready(Err(_))),
        "abandoned resource faults run"
    );
    eprintln!(
        "OwnedSend: unwind wakes={}, cancels={}, requeues={}",
        counts.wakes.get(),
        counts.cancels.get(),
        counts.requeues.get()
    );
    assert!(counts.wakes.get() > 0);
}

// Explicit isolated process only; no default test aborts the test runner.
#[test]
fn external_unwind_second_panic_child() {
    if std::env::var_os("HIBANA_RUN_DOUBLE_PANIC_CHILD").is_some() {
        live_drop(Kind::Recv, true);
    }
}

#[test]
fn external_unwind_parallel_fragment() {
    type Left = Msg<31, u32>;
    type Right = Msg<32, u32>;
    let global = g::par(g::send::<0, 1, Left>(), g::send::<0, 1, Right>());
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let counts = Rc::new(Counts::default());
    let mut slab = [0; 96 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Probe {
                network: network.clone(),
                counts: counts.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(9352);
    let mut a = rv.enter(sid, &p0).unwrap();
    let mut b = rv.enter(sid, &p1).unwrap();
    let [left, mut right] = a.par().unwrap();
    let [mut other_left, mut other_right] = b.par().unwrap();
    check_panic(catch_unwind(AssertUnwindSafe(|| {
        let _left = left;
        panic!("external user panic");
    })));
    assert!(matches!(ready(right.send::<Right>(&29)), Err(_)));
    assert!(matches!(ready(other_left.recv::<Left>()), Err(_)));
    assert!(matches!(ready(other_right.recv::<Right>()), Err(_)));
    assert!(network.queue_is_empty());
    eprintln!(
        "Parallel: unwind wakes={}, cancels={}, requeues={}",
        counts.wakes.get(),
        counts.cancels.get(),
        counts.requeues.get()
    );
}

struct PanicWaker;
impl std::task::Wake for PanicWaker {
    fn wake(self: std::sync::Arc<Self>) {
        self.wake_by_ref()
    }
    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        if std::thread::panicking() {
            panic!("second panic from live-peer waker");
        }
    }
}
#[test]
fn external_unwind_waker_panic_child() {
    if std::env::var_os("HIBANA_RUN_WAKER_PANIC_CHILD").is_none() {
        return;
    }
    type Message = Msg<7, u32>;
    let global = g::send::<0, 1, Message>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let mut slab = [0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    // NOTIFY_RECV_RESOLUTION is false: no transport notification callback.
    let rv = storage
        .init()
        .rendezvous(&mut slab, TestTransport::new())
        .unwrap();
    let sid = SessionId::new(9353);
    let a = rv.enter(sid, &p0).unwrap();
    let mut b = rv.enter(sid, &p1).unwrap();
    let mut recv = pin!(b.recv::<Message>());
    let waker = Waker::from(std::sync::Arc::new(PanicWaker));
    assert!(
        recv.as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending()
    );
    check_panic(catch_unwind(AssertUnwindSafe(|| {
        let _a = a;
        panic!("external user panic");
    })));
}
