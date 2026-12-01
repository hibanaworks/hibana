use core::{
    cell::{Cell, RefCell},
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
        wire::{CodecError, Payload, ReceivedPayload, WireEncode, WirePayload},
    },
};
use std::collections::BTreeMap;

// The encoding is deterministic whenever the application leaves the value unchanged.
struct Bytes(Cell<&'static [u8]>);

impl WireEncode for Bytes {
    fn encode_into(&self, out: &mut [u8]) -> Result<usize, CodecError> {
        let value = self.0.get();
        out.get_mut(..value.len())
            .ok_or(CodecError::Truncated)?
            .copy_from_slice(value);
        Ok(value.len())
    }
}

impl WirePayload for Bytes {
    const SCHEMA_ID: u32 = 0xa77e0057;
    type Decoded<'a> = Vec<u8>;

    fn validate_payload(_: Payload<'_>) -> Result<(), CodecError> {
        Ok(())
    }

    fn decode_validated_payload<'a>(payload: ReceivedPayload<'a, Self>) -> Self::Decoded<'a> {
        payload.as_bytes().to_vec()
    }
}

#[derive(Default)]
struct Observations {
    // Keep separate sender/receiver state for each session, even when polls interleave.
    completed: RefCell<BTreeMap<u32, Vec<u8>>>,
    attempts: RefCell<BTreeMap<u32, Vec<Vec<u8>>>>,
    cancelled: RefCell<Vec<(u32, Vec<u8>)>>,
}

struct Partial<'s>(&'s Observations);

struct Tx {
    sid: u32,
    attempts: usize,
    prefix: Vec<u8>,
}

struct Rx {
    sid: u32,
    bytes: Vec<u8>,
}

impl Transport for Partial<'_> {
    type Tx<'a>
        = Tx
    where
        Self: 'a;
    type Rx<'a>
        = Rx
    where
        Self: 'a;

    fn open<'a>(&'a self, port: PortOpen) -> (Tx, Rx) {
        let sid = port.session_id().raw();
        (
            Tx {
                sid,
                attempts: 0,
                prefix: vec![],
            },
            Rx { sid, bytes: vec![] },
        )
    }

    fn poll_send<'f>(
        &self,
        tx: &mut Tx,
        outgoing: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        let bytes = outgoing.payload().as_bytes();
        self.0
            .attempts
            .borrow_mut()
            .entry(tx.sid)
            .or_default()
            .push(bytes.to_vec());
        if tx.attempts < 2 {
            if let Some(byte) = bytes.get(tx.prefix.len()) {
                tx.prefix.push(*byte);
            }
            tx.attempts += 1;
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            // A conforming retry has the same bytes and length that supplied the prefix.
            // Bounds-check even malformed retries so the test reports an observation mismatch.
            tx.prefix
                .extend_from_slice(bytes.get(tx.prefix.len()..).unwrap_or_default());
            self.0
                .completed
                .borrow_mut()
                .insert(tx.sid, core::mem::take(&mut tx.prefix));
            tx.attempts = 0;
            Poll::Ready(Ok(()))
        }
    }

    fn cancel_send(&self, tx: &mut Tx) {
        self.0
            .cancelled
            .borrow_mut()
            .push((tx.sid, core::mem::take(&mut tx.prefix)));
        tx.attempts = 0;
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Rx,
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        let Some(frame) = self.0.completed.borrow_mut().remove(&rx.sid) else {
            return Poll::Pending;
        };
        rx.bytes = frame;
        Poll::Ready(Ok(ReceivedFrame::deterministic(Payload::new(&rx.bytes))))
    }

    fn requeue<'a>(&self, rx: &mut Rx) -> Result<(), TransportError> {
        self.0
            .completed
            .borrow_mut()
            .insert(rx.sid, rx.bytes.clone());
        Ok(())
    }
}

type Msg = g::Msg<1, Bytes>;

macro_rules! ready {
    ($future:expr, $cx:expr) => {
        match $future.as_mut().poll($cx) {
            Poll::Ready(Ok(value)) => value,
            result => panic!("expected successful completion, got {result:?}"),
        }
    };
}

fn three_polls(first: &'static [u8], second: &'static [u8], third: &'static [u8]) {
    let seen = Observations::default();
    let global = g::send::<0, 1, Msg>();
    let (p0, p1) = (project::<0>(&global), project::<1>(&global));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Partial(&seen))
        .unwrap();
    let sid = SessionId::new(701);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut receiver = rv.enter(sid, &p1).unwrap();
    let payload = Bytes(Cell::new(first));
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut send = pin!(sender.send::<Msg>(&payload));
        assert!(send.as_mut().poll(&mut cx).is_pending());
        payload.0.set(second);
        assert!(send.as_mut().poll(&mut cx).is_pending());
        payload.0.set(third);
        ready!(send, &mut cx);
    }
    let mut recv = pin!(receiver.recv::<Msg>());
    let received = ready!(recv, &mut cx);
    assert_eq!(received, first, "public receiver got a different encoding");
    assert_eq!(
        seen.attempts.borrow()[&701],
        [first, first, first],
        "carrier retry inputs changed"
    );
}

#[test]
fn repeated_pending_preserves_unchanged_payload() {
    three_polls(b"abcd", b"abcd", b"abcd");
}

#[test]
fn repeated_pending_preserves_equal_length_mutations() {
    three_polls(b"abcd", b"WXYZ", b"0123");
}

#[test]
fn growing_payload_does_not_extend_parked_frame() {
    three_polls(b"ab", b"WXYZ", b"0123456789");
}

#[test]
fn shrinking_payload_does_not_truncate_parked_frame() {
    three_polls(b"abcdefg", b"XY", b"");
}

#[test]
fn empty_first_encoding_stays_empty() {
    three_polls(b"", b"WXYZ", b"012345");
}

#[test]
fn interleaved_pending_sends_keep_independent_images() {
    let seen = Observations::default();
    let global = g::send::<0, 1, Msg>();
    let (p0, p1) = (project::<0>(&global), project::<1>(&global));
    let mut slab = [0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Partial(&seen))
        .unwrap();
    let (a, b) = (SessionId::new(711), SessionId::new(712));
    let mut sender_a = rv.enter(a, &p0).unwrap();
    let mut receiver_a = rv.enter(a, &p1).unwrap();
    let mut sender_b = rv.enter(b, &p0).unwrap();
    let mut receiver_b = rv.enter(b, &p1).unwrap();
    let (va, vb) = (Bytes(Cell::new(b"alpha")), Bytes(Cell::new(b"bravo-2")));
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut fa = pin!(sender_a.send::<Msg>(&va));
        let mut fb = pin!(sender_b.send::<Msg>(&vb));
        assert!(fa.as_mut().poll(&mut cx).is_pending());
        assert!(fb.as_mut().poll(&mut cx).is_pending());
        va.0.set(b"XXXXXXXX");
        vb.0.set(b"yy");
        assert!(fb.as_mut().poll(&mut cx).is_pending());
        assert!(fa.as_mut().poll(&mut cx).is_pending());
        ready!(fb, &mut cx);
        ready!(fa, &mut cx);
    }
    let mut ra = pin!(receiver_a.recv::<Msg>());
    let mut rb = pin!(receiver_b.recv::<Msg>());
    assert_eq!(ready!(ra, &mut cx), b"alpha");
    assert_eq!(ready!(rb, &mut cx), b"bravo-2");
    assert_eq!(seen.attempts.borrow()[&711], [b"alpha".as_slice(); 3]);
    assert_eq!(seen.attempts.borrow()[&712], [b"bravo-2".as_slice(); 3]);
}

#[test]
fn cancellation_releases_image_for_same_endpoint_step() {
    let seen = Observations::default();
    let global = g::send::<0, 1, Msg>();
    let (p0, p1) = (project::<0>(&global), project::<1>(&global));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Partial(&seen))
        .unwrap();
    let sid = SessionId::new(727);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut receiver = rv.enter(sid, &p1).unwrap();
    let old = Bytes(Cell::new(b"old bytes"));
    let new = Bytes(Cell::new(b"new bytes"));
    let mut cx = Context::from_waker(Waker::noop());
    {
        let mut first = pin!(sender.send::<Msg>(&old));
        assert!(first.as_mut().poll(&mut cx).is_pending());
        assert!(first.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(seen.cancelled.borrow().as_slice(), &[(727, b"ol".to_vec())]);
    assert!(seen.completed.borrow().is_empty());
    {
        let mut next = pin!(sender.send::<Msg>(&new));
        assert!(next.as_mut().poll(&mut cx).is_pending());
        assert!(next.as_mut().poll(&mut cx).is_pending());
        ready!(next, &mut cx);
    }
    let mut recv = pin!(receiver.recv::<Msg>());
    assert_eq!(ready!(recv, &mut cx), b"new bytes");
    assert_eq!(
        seen.attempts.borrow()[&727],
        [
            b"old bytes".as_slice(),
            b"old bytes",
            b"new bytes",
            b"new bytes",
            b"new bytes"
        ]
    );
}

#[test]
fn repeated_cancellation_reuses_finite_slab_for_long_payloads() {
    const LONG: [u8; 512] = [0xd3; 512];
    let seen = Observations::default();
    let global = g::send::<0, 1, Msg>();
    let (p0, p1) = (project::<0>(&global), project::<1>(&global));
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Partial(&seen))
        .unwrap();
    let sid = SessionId::new(729);
    let mut sender = rv.enter(sid, &p0).unwrap();
    let mut receiver = rv.enter(sid, &p1).unwrap();
    let long = Bytes(Cell::new(&LONG));
    let mut cx = Context::from_waker(Waker::noop());
    // Cumulative initial image size exceeds the entire slab, while only one send is live.
    for _ in 0..96 {
        let mut send = pin!(sender.send::<Msg>(&long));
        assert!(send.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(seen.cancelled.borrow().len(), 96);
    assert!(seen.completed.borrow().is_empty());
    {
        let mut final_send = pin!(sender.send::<Msg>(&long));
        assert!(final_send.as_mut().poll(&mut cx).is_pending());
        assert!(final_send.as_mut().poll(&mut cx).is_pending());
        ready!(final_send, &mut cx);
    }
    let mut recv = pin!(receiver.recv::<Msg>());
    assert_eq!(ready!(recv, &mut cx), LONG);
}
