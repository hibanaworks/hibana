use crate::common::{TestRx, TestTransport, TestTx};
use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use hibana::{
    g,
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        transport::{Outgoing, PortOpen, ReceivedFrame, Transport, TransportError},
    },
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

struct PanicOnNotify {
    inner: TestTransport,
    pending: Rc<Cell<bool>>,
    unwind_wakes: Rc<Cell<usize>>,
    unwind_requeues: Rc<Cell<usize>>,
}

impl Transport for PanicOnNotify {
    const NOTIFY_RECV_RESOLUTION: bool = true;
    type Tx<'a> = TestTx;
    type Rx<'a> = TestRx<'a>;

    fn initial_endpoint_binding(
        &self,
        session: SessionId,
        role: u8,
    ) -> Option<&hibana::runtime::transport::EndpointBinding> {
        self.inner.initial_endpoint_binding(session, role)
    }

    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        self.inner.open(port)
    }

    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        outgoing: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.inner.poll_send(tx, outgoing, cx)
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
        if std::thread::panicking() {
            self.unwind_requeues.set(self.unwind_requeues.get() + 1);
        }
        self.inner.requeue(rx)
    }

    fn wake_resolved_receivers(&self) {
        if std::thread::panicking() {
            self.unwind_wakes.set(self.unwind_wakes.get() + 1);
        }
        if self.pending.replace(false) {
            panic!("notification after acquisition");
        }
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    let Poll::Ready(value) = pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("the fixture uses an already buffered message");
    };
    value
}

#[derive(Copy, Clone, Debug)]
enum Constructor {
    Recv,
    Offer,
    BranchRecv,
}

fn check_unwind(constructor: Constructor) {
    type Message = g::Msg<218, u32>;
    let global = g::send::<1, 0, Message>();
    let receiver_program = project::<0>(&global);
    let sender_program = project::<1>(&global);
    let network = TestTransport::new();
    let panic_on_notify = Rc::new(Cell::new(false));
    let unwind_wakes = Rc::new(Cell::new(0));
    let unwind_requeues = Rc::new(Cell::new(0));
    let mut receiver_slab = [0u8; 32768];
    let mut sender_slab = [0u8; 32768];
    let mut receiver_kit = SessionKitStorage::uninit();
    let mut sender_kit = SessionKitStorage::uninit();
    let transport = PanicOnNotify {
        inner: network.clone(),
        pending: panic_on_notify.clone(),
        unwind_wakes: unwind_wakes.clone(),
        unwind_requeues: unwind_requeues.clone(),
    };
    let receiver_runtime = receiver_kit
        .init()
        .rendezvous(&mut receiver_slab, transport)
        .unwrap();
    let sender_runtime = sender_kit
        .init()
        .rendezvous(&mut sender_slab, network.clone())
        .unwrap();
    let sid = SessionId::new(9338);
    let mut receiver = receiver_runtime.enter(sid, &receiver_program).unwrap();
    let mut sender = sender_runtime.enter(sid, &sender_program).unwrap();
    ready(sender.send::<Message>(&29)).unwrap();
    let (header, payload) = network.queued_frame(0);

    let interrupted = catch_unwind(AssertUnwindSafe(|| match constructor {
        Constructor::Recv => {
            panic_on_notify.set(true);
            drop(receiver.recv::<Message>());
        }
        Constructor::Offer => {
            panic_on_notify.set(true);
            drop(receiver.offer());
        }
        Constructor::BranchRecv => {
            let branch = ready(receiver.offer()).unwrap();
            assert_eq!(branch.label(), 218);
            assert!(network.queue_is_empty());
            panic_on_notify.set(true);
            drop(branch.recv::<Message>());
        }
    }));
    assert_eq!(
        interrupted.unwrap_err().downcast_ref::<&str>(),
        Some(&"notification after acquisition")
    );
    assert_eq!(
        (unwind_wakes.get(), unwind_requeues.get()),
        (0, 0),
        "{constructor:?}"
    );
    // The next regular entry drains the interrupted constructor before acquiring.
    // An unpolled fresh offer leaves the original frame available for inspection.
    drop(receiver.offer());
    assert!(
        !network.queue_is_empty(),
        "lost frame after {constructor:?}"
    );
    let (restored_header, restored_payload) = network.queued_frame(0);
    assert_eq!(restored_header.bytes(), header.bytes());
    assert_eq!(restored_payload, payload);
    assert_eq!(ready(receiver.recv::<Message>()).unwrap(), 29);
    assert!(network.queue_is_empty());
}

#[test]
fn direct_receive_unwound_during_initialization() {
    check_unwind(Constructor::Recv);
}

#[test]
fn direct_offer_unwound_during_initialization() {
    check_unwind(Constructor::Offer);
}

#[test]
fn branch_receive_unwound_during_conversion() {
    check_unwind(Constructor::BranchRecv);
}

#[test]
fn branch_send_conversion_unwind() {
    use hibana::runtime::resolver::{DecisionArm, ResolverRef};
    type Message = g::Msg<218, u32>;
    type Other = g::Msg<219, ()>;
    let global = g::route(g::send::<0, 1, Message>(), g::send::<0, 1, Other>()).resolve::<123>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let pending = Rc::new(Cell::new(false));
    let wakes = Rc::new(Cell::new(0));
    let requeues = Rc::new(Cell::new(0));
    let transport = PanicOnNotify {
        inner: network.clone(),
        pending: pending.clone(),
        unwind_wakes: wakes.clone(),
        unwind_requeues: requeues.clone(),
    };
    let mut slab = [0; 96 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit.init().rendezvous(&mut slab, transport).unwrap();
    rv.set_resolver(
        &p0,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(9339);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let interrupted = catch_unwind(AssertUnwindSafe(|| {
        let branch = ready(sender.offer()).unwrap();
        assert_eq!(branch.label(), 218);
        pending.set(true);
        // The erased input can no longer be accessed after this stack unwinds.
        let abandoned_payload = 17;
        drop(branch.send::<Message>(&abandoned_payload));
    }));
    assert_eq!(
        interrupted.unwrap_err().downcast_ref::<&str>(),
        Some(&"notification after acquisition")
    );
    let observed = (wakes.get(), requeues.get());
    eprintln!("branch-send conversion unwind callbacks: {observed:?}");
    // Check recovery before asserting the absence of unwind callbacks.
    assert!(network.queue_is_empty());
    let payload = 29;
    let branch = ready(sender.offer()).unwrap();
    ready(branch.send::<Message>(&payload)).unwrap();
    assert_eq!(ready(peer.recv::<Message>()).unwrap(), 29);
    assert!(network.queue_is_empty());
    assert_eq!(observed, (0, 0));
}

#[test]
fn direct_send_notification_unwind_retains_live_future() {
    type Message = g::Msg<220, u32>;
    let global = g::send::<0, 1, Message>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let pending = Rc::new(Cell::new(false));
    let wakes = Rc::new(Cell::new(0));
    let requeues = Rc::new(Cell::new(0));
    let mut slab = [0; 32768];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(
            &mut slab,
            PanicOnNotify {
                inner: network.clone(),
                pending: pending.clone(),
                unwind_wakes: wakes.clone(),
                unwind_requeues: requeues.clone(),
            },
        )
        .unwrap();
    let sid = SessionId::new(9340);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let payload = 41;
    {
        let mut send = pin!(sender.send::<Message>(&payload));
        let mut cx = Context::from_waker(Waker::noop());
        pending.set(true);
        let interrupted = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll(&mut cx)));
        assert_eq!(
            interrupted.unwrap_err().downcast_ref::<&str>(),
            Some(&"notification after acquisition")
        );
        assert!(network.queue_is_empty());
        assert!(matches!(send.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    }
    assert_eq!(ready(peer.recv::<Message>()).unwrap(), 41);
    assert!(network.queue_is_empty());
    assert_eq!((wakes.get(), requeues.get()), (0, 0));
}

#[path = "committed_notification.rs"]
mod committed_notification;
