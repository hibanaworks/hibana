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
            EndpointBinding, Outgoing, PortOpen, ReceivedFrame, SessionRoleBinding, Transport,
            TransportError,
        },
    },
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::Arc,
    task::Wake,
};

use super::in_memory;

#[derive(Clone)]
struct CountPorts {
    inner: in_memory::InMemoryTransport,
    open_rx: Rc<Cell<usize>>,
}

struct CountRx {
    inner: in_memory::Rx,
    count: Rc<Cell<usize>>,
}

impl Drop for CountRx {
    fn drop(&mut self) {
        self.count.set(self.count.get() - 1);
    }
}

impl Transport for CountPorts {
    type Tx<'a> = in_memory::Tx;
    type Rx<'a> = CountRx;
    const NOTIFY_RECV_RESOLUTION: bool = true;

    fn session_role_binding(
        &self,
        session: SessionId,
        role: u8,
    ) -> Option<impl core::ops::Deref<Target = SessionRoleBinding> + '_> {
        self.inner.session_role_binding(session, role)
    }

    fn initial_endpoint_binding(&self, session: SessionId, role: u8) -> Option<&EndpointBinding> {
        self.inner.initial_endpoint_binding(session, role)
    }

    fn open(&self, port: PortOpen) -> (Self::Tx<'_>, Self::Rx<'_>) {
        let (tx, rx) = self.inner.open(port);
        self.open_rx.set(self.open_rx.get() + 1);
        (
            tx,
            CountRx {
                inner: rx,
                count: self.open_rx.clone(),
            },
        )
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
        self.inner.cancel_send(tx)
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Self::Rx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        self.inner.poll_recv(&mut rx.inner, cx)
    }
    fn requeue<'a>(&self, rx: &mut Self::Rx<'a>) -> Result<(), TransportError> {
        self.inner.requeue(&mut rx.inner)
    }
    fn wake_resolved_receivers(&self) {
        self.inner.wake_resolved_receivers()
    }
}

struct InterruptedWaiter;

impl Wake for InterruptedWaiter {
    fn wake(self: Arc<Self>) {
        // Releasing the last waiter runs its interrupting destructor.
        drop(self);
    }
}

impl Drop for InterruptedWaiter {
    fn drop(&mut self) {
        panic!("waiter cleanup interrupted")
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    match pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected ready"),
    }
}

#[test]
fn staged_owned_receive_is_released_if_deferred_waiter_drop_unwinds() {
    type Loan<'r> = Msg<1, Endpoint<'r, 2>>;
    let program = g::seq(g::send::<0, 1, Loan>(), g::send::<2, 3, Msg<2, u32>>());
    let (p0, p1, p2) = (
        project::<0>(&program),
        project::<1>(&program),
        project::<2>(&program),
    );
    let sid = SessionId::new(83);
    // SAFETY: this network has one deployment binding for this session and resource role.
    let binding = unsafe { EndpointBinding::new() };
    let network = in_memory::InMemoryTransport::new([((sid, 2), binding)]);
    let count = Rc::new(Cell::new(0));
    let local = CountPorts {
        inner: network.clone(),
        open_rx: count.clone(),
    };
    let [mut sender_slab, mut receiver_slab] = [[0; 131_072]; 2];
    let mut ss = SessionKitStorage::uninit();
    let mut rs = SessionKitStorage::uninit();
    let sender = ss.init().rendezvous(&mut sender_slab, network).unwrap();
    let receiver = rs.init().rendezvous(&mut receiver_slab, local).unwrap();
    let mut issuer = sender.enter(sid, &p0).unwrap();
    let loan = sender.enter(sid, &p2).unwrap();
    let mut worker = receiver.enter(sid, &p1).unwrap();
    assert!(count.get() > 0);
    {
        let mut receiving = pin!(worker.recv::<Loan>());
        let previous = Waker::from(Arc::new(InterruptedWaiter));
        assert!(
            receiving
                .as_mut()
                .poll(&mut Context::from_waker(&previous))
                .is_pending()
        );
        drop(previous);
        ready(issuer.send::<Loan>(loan)).unwrap();
        let unwind = catch_unwind(AssertUnwindSafe(|| {
            let _ = receiving
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()));
        }));
        let panic = unwind.expect_err("deferred waker destructor runs");
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"waiter cleanup interrupted")
        );
    }
    drop(worker);
    assert_eq!(
        count.get(),
        0,
        "all receiver-side port handles must be destroyed"
    );
}
