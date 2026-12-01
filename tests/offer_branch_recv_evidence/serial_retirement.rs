use super::common::{TestRx, TestTransport, TestTx};
use super::scoped_action::ScopedAction;
use core::{
    cell::{Cell, RefCell},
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

type Once = Rc<ScopedAction>;

struct Carrier {
    inner: TestTransport,
    on_send: Once,
    on_requeue: Once,
    restored: Rc<Cell<usize>>,
    fail_requeue: bool,
}

impl Transport for Carrier {
    type Tx<'a> = TestTx;
    type Rx<'a> = TestRx<'a>;
    fn initial_endpoint_binding(&self, sid: SessionId, role: u8) -> Option<&EndpointBinding> {
        if sid == SessionId::new(1976) && role == 10 {
            self.inner.initial_endpoint_binding(sid, role)
        } else {
            None
        }
    }
    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        self.inner.open(port)
    }
    fn poll_send<'a>(
        &self,
        tx: &mut Self::Tx<'_>,
        message: Outgoing<'a>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.on_send.fire();
        self.inner.poll_send(tx, message, cx)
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
    fn requeue(&self, rx: &mut Self::Rx<'_>) -> Result<(), TransportError> {
        self.inner.requeue(rx)?;
        self.restored.set(self.restored.get() + 1);
        self.on_requeue.fire();
        if self.fail_requeue {
            Err(TransportError::Failed)
        } else {
            Ok(())
        }
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    let mut future = core::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected immediate completion"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    DropView,
    HoldView,
    CompleteFragment,
    RestoreError,
}

#[test]
fn callback_retirements_finish_after_requeue() {
    for scenario in [
        Scenario::DropView,
        Scenario::HoldView,
        Scenario::CompleteFragment,
        Scenario::RestoreError,
    ] {
        run_scenario(scenario);
    }
}

fn run_scenario(scenario: Scenario) {
    type Keep = Msg<31, ()>;
    type Work = Msg<32, ()>;
    type Contact = Msg<33, ()>;
    type Loan<'a> = Msg<34, hibana::Endpoint<'a, 10>>;
    type Other = Msg<35, ()>;
    type Reply = Msg<36, u32>;
    let global = g::seq(
        g::route(
            g::send::<0, 1, Keep>(),
            g::seq(g::send::<0, 1, Loan>(), g::send::<1, 10, Contact>()),
        )
        .resolve::<190>(),
        g::par(
            g::send::<0, 1, Work>(),
            g::par(g::send::<0, 1, Other>(), g::send::<1, 10, Reply>()),
        ),
    );
    let sid = SessionId::new(1976);
    let on_send: Once = Rc::default();
    let on_requeue: Once = Rc::default();
    let restored = Rc::new(Cell::new(0));
    let mut slab = vec![0; 65536];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Carrier {
                inner: TestTransport::new(),
                on_send: on_send.clone(),
                on_requeue: on_requeue.clone(),
                restored: restored.clone(),
                fail_requeue: scenario == Scenario::RestoreError,
            },
        )
        .unwrap();
    let p0 = project::<0>(&global);
    rv.set_resolver(
        &p0,
        ResolverRef::<190>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let mut root = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &project::<1>(&global)).unwrap();
    let view = Rc::new(RefCell::new(Some(
        rv.enter(sid, &project::<10>(&global)).unwrap(),
    )));
    ready(root.send::<Keep>(&())).unwrap();
    ready(peer.recv::<Keep>()).unwrap();
    ready(peer.send::<Reply>(&42)).unwrap();
    let [mut first, mut second] = root.par().unwrap();
    if scenario == Scenario::CompleteFragment {
        ready(second.send::<Other>(&())).unwrap();
    }
    let entered = Rc::new(Cell::new(false));
    let view_loan = view.clone();
    let signaled = entered.clone();
    let mut task = Box::pin(async move {
        let mut parent = view_loan.borrow_mut();
        let preview = parent.as_mut().unwrap().offer().await.unwrap();
        assert_eq!(preview.label(), 36);
        signaled.set(true);
        core::future::pending::<()>().await;
        drop(preview);
    });
    assert!(
        task.as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert!(entered.get());
    let release = view.clone();
    let discard_view = scenario == Scenario::DropView;
    let result = on_send.during(
        move || {
            drop(task);
            if discard_view {
                drop(release.borrow_mut().take());
            }
        },
        || on_requeue.during(move || drop(second), || ready(first.send::<Work>(&()))),
    );
    assert_eq!(restored.get(), 1);
    assert!(on_send.is_empty() && on_requeue.is_empty());
    match scenario {
        Scenario::CompleteFragment => {
            result.unwrap();
            let payload = ready(view.borrow_mut().as_mut().unwrap().recv::<Reply>()).unwrap();
            assert_eq!(payload, 42);
        }
        Scenario::RestoreError => {
            assert!(format!("{result:?}").contains("SessionFault(TransportClosed)"))
        }
        Scenario::DropView | Scenario::HoldView => {
            assert!(format!("{result:?}").contains("SessionFault(EndpointDropped)"))
        }
    }
}
