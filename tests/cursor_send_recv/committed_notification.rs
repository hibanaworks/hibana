use super::*;
use hibana::runtime::resolver::{DecisionArm, ResolverRef};
use hibana::{Endpoint, EndpointError, SendRequest};

fn notify(network: &TestTransport, trigger: &Rc<Cell<bool>>) -> PanicOnNotify {
    PanicOnNotify {
        inner: network.clone(),
        pending: trigger.clone(),
        unwind_wakes: Rc::new(Cell::new(0)),
        unwind_requeues: Rc::new(Cell::new(0)),
    }
}

fn check_interruption(error: EndpointError) {
    assert!(error.is_interrupted());
    assert!(!error.is_unavailable());
    assert!(format!("{error:?}").contains("Interrupted"), "{error:?}");
}

fn interrupt_send<F: SendRequest>(mut send: core::pin::Pin<&mut F>, trigger: &Cell<bool>) {
    let mut cx = Context::from_waker(Waker::noop());
    assert!(matches!(
        send.as_mut().poll_admission(&mut cx),
        Poll::Ready(Ok(()))
    ));
    trigger.set(true);
    let caught = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll(&mut cx)));
    assert!(
        matches!(caught, Err(e) if e.downcast_ref::<&str>() == Some(&"notification after acquisition"))
    );
    for _ in 0..3 {
        let Poll::Ready(Err(error)) = send.as_mut().poll(&mut cx) else {
            panic!("terminal send redispatched")
        };
        check_interruption(error);
        let Poll::Ready(Err(error)) = send.as_mut().poll_admission(&mut cx) else {
            panic!("terminal admission redispatched")
        };
        check_interruption(error);
    }
}

#[test]
fn borrowed_branch_committed_before_notification() {
    type Left = g::Msg<218, u32>;
    type Right = g::Msg<219, ()>;
    type Next = g::Msg<220, u32>;
    let global = g::seq(
        g::route(g::send::<0, 1, Left>(), g::send::<0, 1, Right>()).resolve::<123>(),
        g::send::<0, 1, Next>(),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let trigger = Rc::new(Cell::new(false));
    let mut slab = [0; 96 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(&mut slab, notify(&network, &trigger))
        .unwrap();
    rv.set_resolver(
        &p0,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(9460);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    {
        let branch = ready(sender.offer()).unwrap();
        assert_eq!(branch.label(), 218);
        let send = pin!(branch.send::<Left>(&29));
        interrupt_send(send, &trigger);
    }
    assert_eq!(ready(peer.recv::<Left>()).unwrap(), 29);
    ready(sender.send::<Next>(&42)).unwrap();
    assert_eq!(ready(peer.recv::<Next>()).unwrap(), 42);
    assert!(network.queue_is_empty());
}

#[test]
fn owned_branch_committed_before_notification() {
    type Loan<'r> = g::Msg<1, Endpoint<'r, 2>>;
    type Other = g::Msg<2, ()>;
    type Work = g::Msg<3, u32>;
    let global = g::seq(
        g::route(g::send::<0, 1, Loan>(), g::send::<0, 1, Other>()).resolve::<123>(),
        g::send::<2, 0, Work>(),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p2 = project::<2>(&global);
    let network = TestTransport::new();
    let trigger = Rc::new(Cell::new(false));
    let mut slab = [0; 96 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(&mut slab, notify(&network, &trigger))
        .unwrap();
    rv.set_resolver(
        &p0,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(9461);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let resource = rv.enter(sid, &p2).unwrap();
    {
        let branch = ready(sender.offer()).unwrap();
        assert_eq!(branch.label(), 1);
        let send = pin!(branch.send::<Loan>(resource));
        interrupt_send(send, &trigger);
    }
    let mut transferred = ready(peer.recv::<Loan>()).unwrap();
    ready(transferred.send::<Work>(&29)).unwrap();
    assert_eq!(ready(sender.recv::<Work>()).unwrap(), 29);
    assert!(network.queue_is_empty());
}

#[derive(Clone, Copy)]
enum ReceivePath {
    Direct,
    Branch,
    Offer,
}

fn interrupt_receive<F: Future<Output = Result<V, EndpointError>>, V>(
    mut f: core::pin::Pin<&mut F>,
    trigger: &Cell<bool>,
) {
    trigger.set(true);
    let mut cx = Context::from_waker(Waker::noop());
    let caught = catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(&mut cx)));
    assert!(
        matches!(caught, Err(e) if e.downcast_ref::<&str>()==Some(&"notification after acquisition"))
    );
    for _ in 0..3 {
        let Poll::Ready(Err(error)) = f.as_mut().poll(&mut cx) else {
            panic!("interrupted receive continued")
        };
        check_interruption(error);
    }
}

fn receive_case(path: ReceivePath) {
    type First = g::Msg<11, u32>;
    type Next = g::Msg<12, u32>;
    let global = g::seq(g::send::<0, 1, First>(), g::send::<0, 1, Next>());
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let trigger = Rc::new(Cell::new(false));
    let mut slab = [0; 64 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(&mut slab, notify(&network, &trigger))
        .unwrap();
    let sid = SessionId::new(9462);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    ready(sender.send::<First>(&29)).unwrap();
    ready(sender.send::<Next>(&42)).unwrap();
    match path {
        ReceivePath::Direct => {
            interrupt_receive(pin!(peer.recv::<First>()), &trigger);
        }
        ReceivePath::Branch => {
            let branch = ready(peer.offer()).unwrap();
            assert_eq!(branch.label(), 11);
            interrupt_receive(pin!(branch.recv::<First>()), &trigger);
        }
        ReceivePath::Offer => {
            interrupt_receive(pin!(peer.offer()), &trigger);
            assert_eq!(ready(peer.recv::<First>()).unwrap(), 29);
        }
    }
    assert_eq!(ready(peer.recv::<Next>()).unwrap(), 42);
    assert!(network.queue_is_empty());
}

#[test]
fn receive_committed_before_notification() {
    receive_case(ReceivePath::Direct);
}
#[test]
fn branch_receive_committed_before_notification() {
    receive_case(ReceivePath::Branch);
}
#[test]
fn offer_published_before_notification() {
    receive_case(ReceivePath::Offer);
}

#[test]
fn terminal_admission_error_before_notification() {
    type Msg = g::Msg<21, u32>;
    let global = g::send::<0, 1, Msg>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let trigger = Rc::new(Cell::new(false));
    let mut slab = [0; 64 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(&mut slab, notify(&network, &trigger))
        .unwrap();
    let sid = SessionId::new(9463);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let peer = rv.enter(sid, &p1).unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    let mut send = pin!(sender.send::<Msg>(&29));
    assert!(matches!(
        send.as_mut().poll_admission(&mut cx),
        Poll::Ready(Ok(()))
    ));
    drop(peer);
    trigger.set(true);
    let caught = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll_admission(&mut cx)));
    assert!(
        matches!(caught, Err(e) if e.downcast_ref::<&str>() == Some(&"notification after acquisition"))
    );
    for _ in 0..3 {
        let Poll::Ready(Err(error)) = send.as_mut().poll_admission(&mut cx) else {
            panic!("terminal admission redispatched")
        };
        check_interruption(error);
        let Poll::Ready(Err(error)) = send.as_mut().poll(&mut cx) else {
            panic!("terminal send redispatched")
        };
        check_interruption(error);
    }
    assert!(network.queue_is_empty());
}

#[test]
fn successful_admission_and_pending_notification_keep_send_pollable() {
    type Msg = g::Msg<22, u32>;
    let global = g::send::<0, 1, Msg>();
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let network = TestTransport::new();
    let trigger = Rc::new(Cell::new(false));
    let mut slab = [0; 64 * 1024];
    let mut kit = SessionKitStorage::uninit();
    let rv = kit
        .init()
        .rendezvous(&mut slab, notify(&network, &trigger))
        .unwrap();
    let sid = SessionId::new(9464);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut send = pin!(sender.send::<Msg>(&29));
        assert!(matches!(
            send.as_mut().poll_admission(&mut cx),
            Poll::Ready(Ok(()))
        ));
        trigger.set(true);
        let caught = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll_admission(&mut cx)));
        assert!(
            matches!(caught, Err(e) if e.downcast_ref::<&str>() == Some(&"notification after acquisition"))
        );
        assert!(matches!(
            send.as_mut().poll_admission(&mut cx),
            Poll::Ready(Ok(()))
        ));
        network.pause_send(0);
        trigger.set(true);
        let caught = catch_unwind(AssertUnwindSafe(|| send.as_mut().poll(&mut cx)));
        assert!(
            matches!(caught, Err(e) if e.downcast_ref::<&str>() == Some(&"notification after acquisition"))
        );
        assert!(network.paused_send_is_waiting(0));
        assert!(network.queue_is_empty());
        network.resume_send();
        assert!(matches!(send.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    }
    assert_eq!(ready(peer.recv::<Msg>()).unwrap(), 29);
    assert!(network.queue_is_empty());
}
