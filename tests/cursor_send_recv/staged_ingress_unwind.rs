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
        transport::{
            FrameDisposition, FrameResolution, Outgoing, PortOpen, ReceivedFrame, Transport,
            TransportError,
        },
    },
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

#[derive(Default)]
struct Observed {
    first: FrameResolution,
    frames: Cell<usize>,
    requeues: Cell<usize>,
    interrupt: Cell<bool>,
}

struct Driver {
    network: TestTransport,
    observed: Rc<Observed>,
}

impl Transport for Driver {
    type Tx<'a> = TestTx;
    type Rx<'a> = TestRx<'a>;

    fn open<'a>(&'a self, port: PortOpen) -> (TestTx, TestRx<'a>) {
        self.network.open(port)
    }

    fn poll_send<'f>(
        &self,
        tx: &mut TestTx,
        frame: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.network.poll_send(tx, frame, cx)
    }

    fn cancel_send(&self, tx: &mut TestTx) {
        self.network.cancel_send(tx);
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut TestRx<'_>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        if self.observed.frames.get() == 1 && self.observed.interrupt.replace(false) {
            assert_eq!(
                self.observed.first.disposition(),
                FrameDisposition::Previewed
            );
            panic!("interrupted while inspecting another lane");
        }
        self.network.poll_recv(rx, cx).map(|result| {
            result.map(|f| {
                self.observed.frames.set(self.observed.frames.get() + 1);
                f.with_resolution(&self.observed.first)
            })
        })
    }

    fn requeue<'a>(&self, rx: &mut TestRx<'a>) -> Result<(), TransportError> {
        self.observed.requeues.set(self.observed.requeues.get() + 1);
        self.network.requeue(rx)
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(future).as_mut().poll(&mut cx) {
        Poll::Ready(r) => r,
        Poll::Pending => panic!("expected the buffered ordinary frame or a terminal fault"),
    }
}

#[test]
fn an_ordinary_receipt_survives_normal_offer_and_resolves_on_other_lane_unwind() {
    type Data = g::Msg<29, u8>;
    type End = g::Msg<32, ()>;
    type Stop = g::Msg<33, ()>;
    let program = g::par(
        g::send::<0, 1, Data>(),
        g::route(g::send::<2, 1, End>(), g::send::<2, 1, Stop>()),
    );
    let sender = project::<0>(&program);
    let receiver = project::<1>(&program);
    for (interrupt, cancel) in [(false, false), (false, true), (true, false)] {
        let network = TestTransport::new();
        let observed = Rc::new(Observed::default());
        let mut slab = [0; 65536];
        let mut store = SessionKitStorage::uninit();
        let driver = Driver {
            network: network.clone(),
            observed: Rc::clone(&observed),
        };
        let rv = store.init().rendezvous(&mut slab, driver).unwrap();
        let sid = SessionId::new(839);
        let mut tx = rv.enter(sid, &sender).unwrap();
        let mut rx = rv.enter(sid, &receiver).unwrap();
        ready(tx.send::<Data>(&11)).unwrap();
        observed.interrupt.set(interrupt);
        let mut op = Box::pin(rx.offer());
        let result = catch_unwind(AssertUnwindSafe(|| ready(op.as_mut())));
        if interrupt {
            match result {
                Err(info) => assert_eq!(
                    info.downcast_ref::<&str>(),
                    Some(&"interrupted while inspecting another lane")
                ),
                Ok(_) => panic!("expected the original callback unwind"),
            }
            assert_eq!(observed.first.disposition(), FrameDisposition::Discarded);
            assert_eq!(observed.frames.get(), 1);
            assert_eq!(observed.requeues.get(), 0);
            let error = ready(op.as_mut())
                .err()
                .expect("ambiguous receive must fault");
            assert!(format!("{error:?}").contains("TransportClosed"));
        } else {
            let preview = result.unwrap().unwrap();
            assert_eq!(preview.label(), 29);
            assert_eq!(observed.first.disposition(), FrameDisposition::Previewed);
            if cancel {
                drop(preview);
                drop(op);
                assert_eq!(network.queued_frame(1).1, [11]);
                assert_eq!(ready(rx.recv::<Data>()).unwrap(), 11);
            } else {
                assert_eq!(ready(preview.recv::<Data>()).unwrap(), 11);
            }
            assert_eq!(observed.first.disposition(), FrameDisposition::Committed);
            assert_eq!(observed.frames.get(), 1 + usize::from(cancel));
            assert_eq!(observed.requeues.get(), usize::from(cancel));
        }
        assert!(network.queue_is_empty());
    }
}
