// Public-API regression controls for payload ownership across co-resident sessions.
use core::{
    cell::Cell,
    future::Future,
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
use std::{cell::RefCell, rc::Rc};

struct Bytes {
    value: Cell<u8>,
    len: usize,
}
impl WireEncode for Bytes {
    fn encode_into(&self, dst: &mut [u8]) -> Result<usize, CodecError> {
        let count = if self.len == usize::MAX {
            dst.len()
        } else {
            self.len
        };
        dst.get_mut(..count)
            .ok_or(CodecError::Malformed)?
            .fill(self.value.get());
        Ok(count)
    }
}
impl WirePayload for Bytes {
    const SCHEMA_ID: u32 = 0xa77e0012;
    type Decoded<'a> = usize;
    fn validate_payload(_: Payload<'_>) -> Result<(), CodecError> {
        Ok(())
    }
    fn decode_validated_payload<'a>(x: ReceivedPayload<'a, Self>) -> usize {
        x.as_bytes().len()
    }
}

#[derive(Default)]
struct Counters {
    cancels: Cell<usize>,
    copies: RefCell<Vec<(u8, usize)>>,
}
#[derive(Clone, Default)]
struct Meter(Rc<Counters>);
impl Transport for Meter {
    type Tx<'a> = Option<Vec<u8>>;
    type Rx<'a> = ();
    fn open<'a>(&'a self, _: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        (None, ())
    }
    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        frame: Outgoing<'f>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        let bytes = frame.payload().as_bytes();
        if let Some(first) = tx.take() {
            assert_eq!(first.as_slice(), bytes, "retry changed the staged frame");
            self.0
                .copies
                .borrow_mut()
                .push((bytes.first().copied().unwrap_or(0), bytes.len()));
            Poll::Ready(Ok(()))
        } else {
            *tx = Some(bytes.to_vec());
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    }
    fn cancel_send(&self, tx: &mut Self::Tx<'_>) {
        assert!(tx.take().is_some(), "cancel without transport-owned bytes");
        self.0.cancels.set(self.0.cancels.get() + 1);
    }
    fn poll_recv<'a>(
        &'a self,
        _: &'a mut Self::Rx<'_>,
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        Poll::Pending
    }
    fn requeue<'a>(&self, _: &mut Self::Rx<'a>) -> Result<(), TransportError> {
        Err(TransportError::Failed)
    }
}

#[test]
fn parked_frames_survive_new_actor_out_of_order_drop_and_out_of_order_completion() {
    type M = g::Msg<1, Bytes>;
    let global = g::send::<0, 1, M>();
    let prog = project::<0>(&global);
    let meter = Meter::default();
    let mut slab = [0; 32 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage.init().rendezvous(&mut slab, meter.clone()).unwrap();
    let mut a = rv.enter(SessionId::new(101), &prog).unwrap();
    let mut b = rv.enter(SessionId::new(102), &prog).unwrap();
    let pa = Bytes {
        value: Cell::new(10),
        len: 1001,
    };
    let pb = Bytes {
        value: Cell::new(11),
        len: 1533,
    };
    let mut fa = Box::pin(a.send::<M>(&pa));
    let mut fb = Box::pin(b.send::<M>(&pb));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(fa.as_mut().poll(&mut cx).is_pending());
    assert!(fb.as_mut().poll(&mut cx).is_pending());
    pa.value.set(200);
    pb.value.set(201);
    let mut c = rv.enter(SessionId::new(103), &prog).unwrap();
    let pc = Bytes {
        value: Cell::new(12),
        len: 999,
    };
    let mut fc = Box::pin(c.send::<M>(&pc));
    assert!(fc.as_mut().poll(&mut cx).is_pending());
    pc.value.set(202);
    drop(fa);
    assert!(matches!(fb.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert!(matches!(fc.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert_eq!(meter.0.cancels.get(), 1);
    assert_eq!(meter.0.copies.borrow().as_slice(), &[(11, 1533), (12, 999)]);
}

#[test]
fn repeated_pending_cancellation_reclaims_capacity_and_empty_frames_finish() {
    type M = g::Msg<1, Bytes>;
    let global = g::send::<0, 1, M>();
    let prog = project::<0>(&global);
    let meter = Meter::default();
    let mut slab = [0; 8192];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage.init().rendezvous(&mut slab, meter.clone()).unwrap();
    let mut endpoint = rv.enter(SessionId::new(301), &prog).unwrap();
    let value = Bytes {
        value: Cell::new(9),
        len: 1024,
    };
    let mut cx = Context::from_waker(Waker::noop());
    for _ in 0..64 {
        let mut f = Box::pin(endpoint.send::<M>(&value));
        assert!(f.as_mut().poll(&mut cx).is_pending());
        drop(f);
    }
    assert_eq!(meter.0.cancels.get(), 64);
    let empty = Bytes {
        value: Cell::new(7),
        len: 0,
    };
    let mut f = Box::pin(endpoint.send::<M>(&empty));
    assert!(f.as_mut().poll(&mut cx).is_pending());
    assert!(matches!(f.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert_eq!(meter.0.copies.borrow().as_slice(), &[(0, 0)]);
}

#[test]
fn first_pending_without_room_for_bookkeeping_cancels_once_and_preserves_other_sessions() {
    type M = g::Msg<1, Bytes>;
    let global = g::send::<0, 1, M>();
    let prog = project::<0>(&global);
    let meter = Meter::default();
    let mut slab = [0; 16 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage.init().rendezvous(&mut slab, meter.clone()).unwrap();
    let mut other = rv.enter(SessionId::new(401), &prog).unwrap();
    let mut limited = rv.enter(SessionId::new(402), &prog).unwrap();
    let old = Bytes {
        value: Cell::new(7),
        len: 1000,
    };
    let fill = Bytes {
        value: Cell::new(8),
        len: usize::MAX,
    };
    let mut held = Box::pin(other.send::<M>(&old));
    let mut limited_send = Box::pin(limited.send::<M>(&fill));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(held.as_mut().poll(&mut cx).is_pending());
    let Poll::Ready(Err(failed)) = limited_send.as_mut().poll(&mut cx) else {
        panic!("expected local snapshot capacity failure")
    };
    assert!(format!("{failed:?}").contains("Transport(C)"), "{failed:?}");
    assert_eq!(meter.0.cancels.get(), 1);
    drop(limited_send);
    assert_eq!(meter.0.cancels.get(), 1);
    old.value.set(99);
    assert!(matches!(held.as_mut().poll(&mut cx), Poll::Ready(Ok(()))));
    assert_eq!(meter.0.copies.borrow().as_slice(), &[(7, 1000)]);
}
