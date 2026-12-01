use super::scoped_action::ScopedAction;
// One completed co-resident view is closed while the root still owes a receive.
// The callback owns the root and can drop it before the first close returns.

use super::common::{TestRx, TestTransport, TestTx};
use core::{
    future::Future,
    task::{Context, Poll, Waker},
};
use hibana::{
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        resolver::{DecisionArm, ResolverRef},
        transport::{
            EndpointBinding, Outgoing, PortOpen, ReceivedFrame, Transport, TransportError,
        },
    },
};
use std::rc::Rc;

type Callback = Rc<ScopedAction>;
struct TxHandle {
    tx: TestTx,
    callback: Callback,
    role: u8,
}
impl Drop for TxHandle {
    fn drop(&mut self) {
        if self.role == 10 {
            self.callback.fire();
        }
    }
}
struct Carrier {
    io: TestTransport,
    callback: Callback,
}
impl Transport for Carrier {
    type Tx<'a> = TxHandle;
    type Rx<'a> = TestRx<'a>;
    fn initial_endpoint_binding(&self, s: SessionId, r: u8) -> Option<&EndpointBinding> {
        self.io.initial_endpoint_binding(s, r)
    }
    fn open<'a>(&'a self, p: PortOpen) -> (TxHandle, TestRx<'a>) {
        let (tx, rx) = self.io.open(p);
        (
            TxHandle {
                tx,
                callback: self.callback.clone(),
                role: p.local_role(),
            },
            rx,
        )
    }
    fn poll_send<'a>(
        &self,
        t: &mut TxHandle,
        out: Outgoing<'a>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.io.poll_send(&mut t.tx, out, cx)
    }
    fn cancel_send(&self, t: &mut TxHandle) {
        self.io.cancel_send(&mut t.tx)
    }
    fn poll_recv<'a>(
        &'a self,
        r: &'a mut TestRx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        self.io.poll_recv(r, cx)
    }
    fn requeue(&self, r: &mut TestRx<'_>) -> Result<(), TransportError> {
        self.io.requeue(r)
    }
}
fn ready<F: Future>(f: F) -> F::Output {
    let mut f = core::pin::pin!(f);
    match f.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("unexpected Pending"),
    }
}
fn check(nested: bool) {
    type Keep = Msg<31, ()>;
    type Work = Msg<32, ()>;
    type Contact = Msg<33, ()>;
    type Loan<'r> = Msg<34, hibana::Endpoint<'r, 10>>;
    let global = g::seq(
        g::route(
            g::send::<0, 1, Keep>(),
            g::seq(g::send::<0, 1, Loan>(), g::send::<1, 10, Contact>()),
        )
        .resolve::<190>(),
        g::send::<1, 0, Work>(),
    );
    let p0 = project::<0>(&global);
    let p1 = project::<1>(&global);
    let p10 = project::<10>(&global);
    let sid = SessionId::new(1975);
    let io = TestTransport::new();
    let hook: Callback = Rc::default();
    let mut slab = vec![0; 65536];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Carrier {
                io,
                callback: hook.clone(),
            },
        )
        .unwrap();
    rv.set_resolver(
        &p0,
        ResolverRef::<190>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let mut root = rv.enter(sid, &p0).unwrap();
    let sibling = rv.enter(sid, &p10).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    ready(root.send::<Keep>(&())).unwrap();
    ready(peer.recv::<Keep>()).unwrap();
    if !nested {
        drop(sibling);
        let result = ready(peer.send::<Work>(&()));
        result.expect("disposing only the completed view preserves the remaining communication");
        return;
    }
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hook.during(
            move || {
                drop(root);
                panic!("interrupted completed-view cleanup");
            },
            || drop(sibling),
        )
    }))
    .expect_err("destructor callback ran");
    assert_eq!(
        panic.downcast_ref::<&str>(),
        Some(&"interrupted completed-view cleanup")
    );
    let result = ready(peer.send::<Work>(&()));
    assert!(
        format!("{result:?}").contains("SessionFault(EndpointDropped)"),
        "{result:?}"
    );
}

#[test]
fn unfinished_sibling_fault_survives_interrupted_completed_view_close() {
    check(false);
    check(true);
}
