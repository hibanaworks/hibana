use core::{
    cell::Cell,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::Wake,
};

use hibana::{
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        wire::{CodecError, Payload, ReceivedPayload, WireEncode, WirePayload},
    },
};

#[path = "../../examples/support/in_memory.rs"]
mod in_memory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behavior {
    Accept,
    Reject,
    Unwind,
}

thread_local! {
    static VALIDATION: Cell<(Behavior, usize)> = const { Cell::new((Behavior::Accept, 0)) };
    static DECODES: Cell<usize> = const { Cell::new(0) };
    static INTERRUPT_DECODE: Cell<bool> = const { Cell::new(false) };
}

struct CountWakes(AtomicUsize);

impl Wake for CountWakes {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct CheckedByte(u8);

impl WireEncode for CheckedByte {
    fn encode_into(&self, out: &mut [u8]) -> Result<usize, CodecError> {
        *out.first_mut().ok_or(CodecError::Truncated)? = self.0;
        Ok(1)
    }
}

impl WirePayload for CheckedByte {
    const SCHEMA_ID: u32 = 0x4000_00e1;
    type Decoded<'a> = u8;

    fn validate_payload(input: Payload<'_>) -> Result<(), CodecError> {
        VALIDATION.with(|slot| {
            let (behavior, count) = slot.get();
            slot.set((behavior, count + 1));
            match behavior {
                Behavior::Accept if input.as_bytes() == [21] => Ok(()),
                Behavior::Accept | Behavior::Reject => Err(CodecError::Malformed),
                Behavior::Unwind => panic!("validation interrupted"),
            }
        })
    }

    fn decode_validated_payload<'a>(input: ReceivedPayload<'a, Self>) -> u8 {
        DECODES.with(|count| count.set(count.get() + 1));
        if INTERRUPT_DECODE.replace(false) {
            panic!("interrupted committed decoder");
        }
        input.as_bytes()[0]
    }
}

fn ready<F: Future>(future: F) -> F::Output {
    match pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected a ready operation"),
    }
}

#[test]
fn validation_unwind_discards_each_direct_or_offered_receipt_and_fences_its_run() {
    type Message = Msg<7, CheckedByte>;
    type Reply = Msg<8, u32>;

    for offered in [false, true] {
        for (behavior, drop_receiver) in [
            (Behavior::Accept, false),
            (Behavior::Reject, false),
            (Behavior::Unwind, false),
            (Behavior::Unwind, true),
        ] {
            let program = g::seq(g::send::<0, 1, Message>(), g::send::<1, 0, Reply>());
            let sender_program = project::<0>(&program);
            let receiver_program = project::<1>(&program);
            let transport = in_memory::InMemoryTransport::new([]);
            let mut slab = [0; 131_072];
            let mut storage = SessionKitStorage::uninit();
            let kit = storage
                .init()
                .rendezvous(&mut slab, transport.clone())
                .unwrap();
            let sid = SessionId::new(81);
            let mut sender = kit.enter(sid, &sender_program).unwrap();
            let mut receiver = kit.enter(sid, &receiver_program).unwrap();

            ready(sender.send::<Message>(&CheckedByte(21))).unwrap();
            let counter = Arc::new(CountWakes(AtomicUsize::new(0)));
            let waker = Waker::from(Arc::clone(&counter));
            let mut peer = pin!(sender.recv::<Reply>());
            let mut cx = Context::from_waker(&waker);
            assert!(peer.as_mut().poll(&mut cx).is_pending());
            let wakes_before_validation = counter.0.load(Ordering::SeqCst);
            VALIDATION.with(|slot| slot.set((behavior, 0)));
            DECODES.with(|count| count.set(0));
            let operation = catch_unwind(AssertUnwindSafe(|| {
                if offered {
                    let branch = ready(receiver.offer()).unwrap();
                    assert_eq!(branch.label(), 7);
                    ready(branch.recv::<Message>())
                } else {
                    ready(receiver.recv::<Message>())
                }
            }));

            match behavior {
                Behavior::Accept => assert_eq!(operation.unwrap().unwrap(), 21),
                Behavior::Reject => {
                    let error = operation.unwrap().unwrap_err();
                    assert!(format!("{error:?}").contains("Malformed"), "{error:?}");
                }
                Behavior::Unwind => {
                    let panic = operation.expect_err("application panic must reach its caller");
                    assert_eq!(
                        panic.downcast_ref::<&str>(),
                        Some(&"validation interrupted")
                    );
                }
            }
            if behavior != Behavior::Accept {
                if behavior == Behavior::Unwind {
                    assert_eq!(counter.0.load(Ordering::SeqCst), wakes_before_validation);
                }
                if drop_receiver {
                    drop(receiver);
                } else {
                    let next = ready(receiver.recv::<Message>()).unwrap_err();
                    assert!(format!("{next:?}").contains("DecodeFailed"), "{next:?}");
                }
                assert!(counter.0.load(Ordering::SeqCst) > wakes_before_validation);
                let error = ready(peer.as_mut()).unwrap_err();
                assert!(format!("{error:?}").contains("DecodeFailed"), "{error:?}");
            } else {
                ready(receiver.send::<Reply>(&42)).unwrap();
                assert_eq!(ready(peer.as_mut()).unwrap(), 42);
            }
            assert_eq!(VALIDATION.with(Cell::get), (behavior, 1));
            assert_eq!(
                DECODES.with(Cell::get),
                usize::from(behavior == Behavior::Accept)
            );
        }
    }
}

fn observe_interrupted_decode<F>(future: F)
where
    F: Future<Output = Result<u8, hibana::EndpointError>>,
{
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    INTERRUPT_DECODE.set(true);
    let interruption = catch_unwind(AssertUnwindSafe(|| future.as_mut().poll(&mut cx)));
    assert_eq!(
        interruption.unwrap_err().downcast_ref::<&str>(),
        Some(&"interrupted committed decoder")
    );
    for _ in 0..3 {
        let Poll::Ready(Err(error)) = future.as_mut().poll(&mut cx) else {
            panic!("interrupted committed decoder must report the terminal result");
        };
        assert!(error.is_interrupted());
        assert!(!error.is_unavailable());
    }
}

#[test]
fn a_committed_decoder_unwind_leaves_the_next_occurrence_usable() {
    type Message = Msg<7, CheckedByte>;
    type Reply = Msg<8, u32>;
    let program = g::seq(g::send::<0, 1, Message>(), g::send::<1, 0, Reply>());
    let sender_program = project::<0>(&program);
    let receiver_program = project::<1>(&program);
    for offered in [false, true] {
        let mut slab = [0; 131_072];
        let mut storage = SessionKitStorage::uninit();
        let kit = storage
            .init()
            .rendezvous(&mut slab, in_memory::InMemoryTransport::new([]))
            .unwrap();
        let sid = SessionId::new(82);
        let mut sender = kit.enter(sid, &sender_program).unwrap();
        let mut receiver = kit.enter(sid, &receiver_program).unwrap();
        VALIDATION.set((Behavior::Accept, 0));
        DECODES.set(0);
        ready(sender.send::<Message>(&CheckedByte(21))).unwrap();
        if offered {
            observe_interrupted_decode(ready(receiver.offer()).unwrap().recv::<Message>());
        } else {
            observe_interrupted_decode(receiver.recv::<Message>());
        }
        assert_eq!(VALIDATION.get(), (Behavior::Accept, 1));
        assert_eq!(DECODES.get(), 1);
        ready(receiver.send::<Reply>(&42)).unwrap();
        assert_eq!(ready(sender.recv::<Reply>()).unwrap(), 42);
    }
}
