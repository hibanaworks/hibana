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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Read,
    BeforeRequeue,
    AfterRequeue,
}

struct Driver {
    interrupt: Interrupt,
    inner: TestTransport,
    reads: Rc<Cell<usize>>,
}

impl Transport for Driver {
    type Tx<'a> = TestTx;
    type Rx<'a> = TestRx<'a>;

    fn open<'a>(&'a self, port: PortOpen) -> (TestTx, TestRx<'a>) {
        self.inner.open(port)
    }

    fn poll_send<'f>(
        &self,
        tx: &mut TestTx,
        frame: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.inner.poll_send(tx, frame, cx)
    }

    fn cancel_send(&self, tx: &mut TestTx) {
        self.inner.cancel_send(tx);
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut TestRx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        let frame = self.inner.poll_recv(rx, cx);
        if matches!(frame, Poll::Ready(Ok(_))) {
            self.reads.set(self.reads.get() + 1);
            if self.interrupt == Interrupt::Read && self.reads.get() == 1 {
                panic!("receive interrupted after dequeue");
            }
        }
        frame
    }

    fn requeue<'a>(&self, rx: &mut TestRx<'a>) -> Result<(), TransportError> {
        if self.interrupt == Interrupt::BeforeRequeue {
            panic!("requeue interrupted before restoration");
        }
        let result = self.inner.requeue(rx);
        if self.interrupt == Interrupt::AfterRequeue {
            panic!("requeue interrupted after restoration");
        }
        result
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    let Poll::Ready(result) = pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    else {
        panic!("expected a buffered frame or terminal fault");
    };
    result
}

fn check(offered: bool) {
    type Data = g::Msg<29, u8>;
    type End = g::Msg<32, ()>;
    let global = g::route(g::send::<0, 1, Data>(), g::send::<0, 1, End>()).roll();
    let sender = project::<0>(&global);
    let receiver = project::<1>(&global);
    let network = TestTransport::new();
    let reads = Rc::new(Cell::new(0));
    let driver = Driver {
        inner: network.clone(),
        reads: Rc::clone(&reads),
        interrupt: Interrupt::Read,
    };
    let mut slab = [0; 65536];
    let mut store = SessionKitStorage::uninit();
    let rv = store.init().rendezvous(&mut slab, driver).unwrap();
    let sid = SessionId::new(839);
    let mut tx = rv.enter(sid, &sender).unwrap();
    let mut rx = rv.enter(sid, &receiver).unwrap();

    ready(tx.send::<Data>(&11)).unwrap();
    ready(tx.send::<Data>(&22)).unwrap();
    let second = network.queued_frame_at(1, 1);
    assert_eq!(network.queued_frame_at(1, 0).0, second.0);

    let mut cx = Context::from_waker(Waker::noop());
    let err = if offered {
        let mut op = pin!(rx.offer());
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = op.as_mut().poll(&mut cx);
            }))
            .is_err()
        );
        ready(op.as_mut())
            .err()
            .expect("interrupted offer must fail closed")
    } else {
        let mut op = pin!(rx.recv::<Data>());
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                let _ = op.as_mut().poll(&mut cx);
            }))
            .is_err()
        );
        ready(op.as_mut()).expect_err("interrupted receive must fail closed")
    };
    assert!(format!("{err:?}").contains("TransportClosed"), "{err:?}");
    assert_eq!(reads.get(), 1);
    assert_eq!(network.queued_frame(1), second);
}

#[test]
fn direct_receive_unwind_cannot_consume_the_next_iteration() {
    check(false);
}

#[test]
fn offer_unwind_cannot_consume_the_next_iteration() {
    check(true);
}

#[test]
fn ambiguous_requeue_stops_the_run_on_either_side_of_fifo_restoration() {
    type Data = g::Msg<29, u8>;
    for interrupt in [Interrupt::BeforeRequeue, Interrupt::AfterRequeue] {
        let global = g::send::<0, 1, Data>().roll();
        let sender = project::<0>(&global);
        let receiver = project::<1>(&global);
        let network = TestTransport::new();
        let reads = Rc::new(Cell::new(0));
        let driver = Driver {
            inner: network.clone(),
            reads: Rc::clone(&reads),
            interrupt,
        };
        let mut slab = [0; 65536];
        let mut store = SessionKitStorage::uninit();
        let rv = store.init().rendezvous(&mut slab, driver).unwrap();
        let sid = SessionId::new(839);
        let mut tx = rv.enter(sid, &sender).unwrap();
        let mut rx = rv.enter(sid, &receiver).unwrap();
        ready(tx.send::<Data>(&11)).unwrap();
        ready(tx.send::<Data>(&22)).unwrap();
        let expected_head =
            network.queued_frame_at(1, usize::from(interrupt == Interrupt::BeforeRequeue));
        let preview = ready(rx.offer()).unwrap();
        assert!(catch_unwind(AssertUnwindSafe(|| drop(preview))).is_err());
        let error = ready(rx.recv::<Data>()).expect_err("requeue disposition is ambiguous");
        assert!(
            format!("{error:?}").contains("TransportClosed"),
            "{error:?}"
        );
        assert_eq!(reads.get(), 1);
        assert_eq!(network.queued_frame(1), expected_head);
    }
}
