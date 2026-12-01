// Before a first transport submission, user encoding can unwind and be retried.
// A parked transmission already has its immutable bytes. A SEND_POLL observer
// can still unwind before each transport retry or before normal cancellation.
use super::common::TestTransport;
use core::future::Future;
use core::task::{Context, Poll, Waker};
use hibana::g::{self, Msg};
use hibana::runtime::{
    SessionKitStorage,
    ids::SessionId,
    program::project,
    resolver::{DecisionArm, ResolverRef},
    tap::{self, TapEvent},
    transport::{Outgoing, PortOpen, ReceivedFrame, Transport, TransportError},
    wire::{CodecError, Payload, ReceivedPayload, WireEncode, WirePayload},
};
use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

struct Bytes {
    calls: Cell<u8>,
    panic_at: u8,
    panic_count: u8,
    byte: u8,
}

impl WireEncode for Bytes {
    fn encode_into(&self, out: &mut [u8]) -> Result<usize, CodecError> {
        let n = self.calls.get() + 1;
        self.calls.set(n);
        if (self.panic_at..self.panic_at + self.panic_count).contains(&n) {
            panic!("send encoder interrupted");
        }
        out[0] = self.byte;
        Ok(1)
    }
}

impl WirePayload for Bytes {
    const SCHEMA_ID: u32 = 0x1175_0110;
    type Decoded<'a> = u8;
    fn validate_payload(input: Payload<'_>) -> Result<(), CodecError> {
        if input.as_bytes().len() == 1 {
            Ok(())
        } else {
            Err(CodecError::Malformed)
        }
    }
    fn decode_validated_payload<'a>(input: ReceivedPayload<'a, Self>) -> u8 {
        input.as_bytes()[0]
    }
}

#[derive(Clone)]
struct Meter {
    inner: TestTransport,
    cancels: Rc<Cell<u8>>,
    polls: Rc<Cell<u8>>,
}

impl Transport for Meter {
    type Tx<'a>
        = <TestTransport as Transport>::Tx<'a>
    where
        Self: 'a;
    type Rx<'a>
        = <TestTransport as Transport>::Rx<'a>
    where
        Self: 'a;

    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        self.inner.open(port)
    }
    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        out: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.polls.set(self.polls.get() + 1);
        self.inner.poll_send(tx, out, cx)
    }
    fn cancel_send(&self, tx: &mut Self::Tx<'_>) {
        assert!(
            !std::thread::panicking(),
            "transport cancellation during unwind"
        );
        assert!(tx.pending_frame.is_some(), "cancel without staged frame");
        self.cancels.set(self.cancels.get() + 1);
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
        self.inner.requeue(rx)
    }
}

fn once<F: Future>(f: F) -> Poll<F::Output> {
    let mut f = core::pin::pin!(f);
    f.as_mut().poll(&mut Context::from_waker(Waker::noop()))
}

fn check(offered: bool, staged: bool, retry: bool) {
    check_panics(offered, staged, retry, 1);
}

fn check_panics(offered: bool, staged: bool, retry: bool, count: u8) {
    type Main = Msg<71, Bytes>;
    type Alt = Msg<72, ()>;
    let program = g::route(g::send::<0, 1, Main>(), g::send::<0, 1, Alt>()).resolve::<123>();
    let p0 = project::<0>(&program);
    let p1 = project::<1>(&program);
    let network = Meter {
        inner: TestTransport::new(),
        cancels: Rc::new(Cell::new(0)),
        polls: Rc::new(Cell::new(0)),
    };
    let observer_interruptions = Cell::new(0u8);
    let observer = |event: TapEvent| {
        let remaining = observer_interruptions.get();
        if remaining != 0 && event.id() == tap::SEND_POLL {
            observer_interruptions.set(remaining - 1);
            panic!("parked send observer interrupted");
        }
    };
    let mut slab = vec![0; 96 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, network.clone())
        .unwrap();
    rv.observe(&observer);
    rv.set_resolver(
        &p0,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(531);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let payload = Bytes {
        calls: Cell::new(0),
        panic_at: if staged { 2 } else { 1 },
        panic_count: count,
        byte: 93,
    };
    let mut cx = Context::from_waker(Waker::noop());
    let mut future: core::pin::Pin<Box<dyn Future<Output = _> + '_>> = if offered {
        let Poll::Ready(Ok(branch)) = once(sender.offer()) else {
            panic!("expected route")
        };
        Box::pin(branch.send::<Main>(&payload))
    } else {
        Box::pin(sender.send::<Main>(&payload))
    };
    if staged {
        network.inner.pause_send(0);
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert!(network.inner.paused_send_is_waiting(0));
        assert_eq!(network.polls.get(), 1);
        network.inner.resume_send();
        observer_interruptions.set(count);
    }
    for _ in 0..count {
        let panic = catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(&mut cx))).unwrap_err();
        let expected_panic = if staged {
            assert_eq!(
                payload.calls.get(),
                1,
                "parked bytes must survive each observer unwind"
            );
            "parked send observer interrupted"
        } else {
            "send encoder interrupted"
        };
        assert_eq!(panic.downcast_ref::<&str>().copied(), Some(expected_panic));
        assert_eq!(
            network.cancels.get(),
            0,
            "cancellation must wait for owner Drop"
        );
        assert_eq!(
            network.polls.get(),
            u8::from(staged),
            "pretransport callback panic must not poll the transport"
        );
        assert!(network.inner.queue_is_empty());
    }
    if retry {
        let result = future.as_mut().poll(&mut cx);
        assert!(matches!(result, Poll::Ready(Ok(()))), "{result:?}");
        if staged {
            assert_eq!(
                payload.calls.get(),
                1,
                "transport retries use their stored bytes"
            );
        }
    }
    drop(future);
    assert_eq!(network.cancels.get(), u8::from(staged && !retry));
    if retry {
        assert!(matches!(once(peer.recv::<Main>()), Poll::Ready(Ok(93))));
    } else {
        // The port may be reused for different bytes after cancellation.
        let fresh = Bytes {
            calls: Cell::new(0),
            panic_at: 0,
            panic_count: 0,
            byte: 87,
        };
        let replacement = if offered {
            let Poll::Ready(Ok(branch)) = once(sender.offer()) else {
                panic!("expected restored route")
            };
            once(branch.send::<Main>(&fresh))
        } else {
            once(sender.send::<Main>(&fresh))
        };
        assert!(
            matches!(replacement, Poll::Ready(Ok(()))),
            "{replacement:?}"
        );
        assert!(matches!(once(peer.recv::<Main>()), Poll::Ready(Ok(87))));
        assert_eq!(network.cancels.get(), u8::from(staged));
    }
    assert!(network.inner.queue_is_empty());
}

#[test]
fn direct_pending_drop() {
    check(false, true, false);
}
#[test]
fn offered_pending_drop() {
    check(true, true, false);
}
#[test]
fn direct_pending_retry() {
    check(false, true, true);
}
#[test]
fn offered_pending_retry() {
    check(true, true, true);
}
#[test]
fn direct_unstaged_drop() {
    check(false, false, false);
}
#[test]
fn offered_unstaged_drop() {
    check(true, false, false);
}

#[test]
fn direct_encoder_retry_before_first_transport_poll() {
    check(false, false, true);
}

#[test]
fn branch_encoder_retry_before_first_transport_poll() {
    check(true, false, true);
}

#[test]
fn repeated_encoder_panics_preserve_retry_and_drop() {
    for offered in [false, true] {
        for staged in [false, true] {
            for retry in [false, true] {
                check_panics(offered, staged, retry, 3);
            }
        }
    }
}

struct LocalUnit(Cell<bool>);

impl WireEncode for LocalUnit {
    fn encode_into(&self, _out: &mut [u8]) -> Result<usize, CodecError> {
        if self.0.replace(false) {
            panic!("local encoder interrupted");
        }
        Ok(0)
    }
}

impl WirePayload for LocalUnit {
    const SCHEMA_ID: u32 = 0;
    type Decoded<'a> = ();
    fn validate_payload(input: Payload<'_>) -> Result<(), CodecError> {
        if input.as_bytes().is_empty() {
            Ok(())
        } else {
            Err(CodecError::Malformed)
        }
    }
    fn decode_validated_payload<'a>(_: ReceivedPayload<'a, Self>) {}
}

#[test]
fn local_encoder_unwind_retries_without_transport() {
    type Action = Msg<73, LocalUnit>;
    let global = g::send::<0, 0, Action>();
    let program = project::<0>(&global);
    let meter = Meter {
        inner: TestTransport::new(),
        polls: Rc::new(Cell::new(0)),
        cancels: Rc::new(Cell::new(0)),
    };
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage.init().rendezvous(&mut slab, meter.clone()).unwrap();
    let mut endpoint = rv.enter(SessionId::new(9470), &program).unwrap();
    let payload = LocalUnit(Cell::new(true));
    let mut f = core::pin::pin!(endpoint.send::<Action>(&payload));
    let mut cx = Context::from_waker(Waker::noop());
    let panic = catch_unwind(AssertUnwindSafe(|| f.as_mut().poll(&mut cx))).unwrap_err();
    assert_eq!(
        panic.downcast_ref::<&str>().copied(),
        Some("local encoder interrupted")
    );
    assert!(matches!(f.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert_eq!((meter.polls.get(), meter.cancels.get()), (0, 0));
}
