// Black-box synchronous regression using only the public Hibana API.
// A first poll retires a sibling from the encoder. When the transport is
// already parked its bytes are frozen; retire the sibling from the final
// pretransport SEND_POLL observer instead.
use super::{common, scoped_action::ScopedAction};

use core::future::Future;
use core::task::{Context, Poll, Waker};
use hibana::g::{self, Msg};
use hibana::runtime::{
    SessionKitStorage,
    ids::SessionId,
    program::{RoleProgram, project},
    resolver::{DecisionArm, ResolverRef},
    tap::{self, TapEvent},
    wire::{CodecError, Payload, ReceivedPayload, WireEncode, WirePayload},
};
use std::cell::Cell;
use std::rc::Rc;

struct Hooks;
thread_local! {
    static ON_ENCODING: ScopedAction = ScopedAction::default();
    static ON_PARKED_POLL: ScopedAction = ScopedAction::default();
}

impl WireEncode for Hooks {
    fn encode_into(&self, _: &mut [u8]) -> Result<usize, CodecError> {
        assert!(
            ON_ENCODING.with(ScopedAction::fire),
            "encoder called exactly once"
        );
        Ok(0)
    }
}

impl WirePayload for Hooks {
    const SCHEMA_ID: u32 = 0x5374_6500;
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

fn once<F: Future>(f: F) -> Poll<F::Output> {
    let mut f = core::pin::pin!(f);
    f.as_mut().poll(&mut Context::from_waker(Waker::noop()))
}

#[derive(Clone, Copy)]
enum Sibling {
    Unfinished,
    Completed,
    ForgottenSend,
    ForgottenOffer,
}

fn check(scenario: Sibling, offer: bool, repoll: bool) {
    type Main = Msg<101, Hooks>;
    type Side = Msg<102, ()>;
    type Alternative = Msg<103, ()>;
    let program = g::par(
        g::route(g::send::<0, 1, Main>(), g::send::<0, 1, Alternative>()).resolve::<123>(),
        g::send::<0, 1, Side>(),
    );
    let p0: RoleProgram<0> = project(&program);
    let p1: RoleProgram<1> = project(&program);
    let transport = common::TestTransport::new();
    let observer = |event: TapEvent| {
        if event.id() == tap::SEND_POLL {
            ON_PARKED_POLL.with(ScopedAction::fire);
        }
    };
    let mut slab = vec![0; 128 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, transport.clone())
        .unwrap();
    rv.observe(&observer);
    rv.set_resolver(
        &p0,
        ResolverRef::<123>::decision_state(&(), |_| Ok(DecisionArm::Left)),
    )
    .unwrap();
    let sid = SessionId::new(201);
    let mut client = rv.enter(sid, &p0).unwrap();
    let mut peer = rv.enter(sid, &p1).unwrap();
    let [mut main, mut side] = client.par().unwrap();
    match scenario {
        Sibling::Completed => assert!(matches!(once(side.send::<Side>(&())), Poll::Ready(Ok(())))),
        Sibling::ForgottenSend => core::mem::forget(side.send::<Side>(&())),
        Sibling::ForgottenOffer => core::mem::forget(side.offer()),
        Sibling::Unfinished => {}
    }
    let mut current: core::pin::Pin<Box<dyn Future<Output = _> + '_>> = if offer {
        let Poll::Ready(Ok(branch)) = once(main.offer()) else {
            panic!("expected a selected branch");
        };
        assert_eq!(branch.label(), 101);
        Box::pin(branch.send::<Main>(&Hooks))
    } else {
        Box::pin(main.send::<Main>(&Hooks))
    };
    let mut context = Context::from_waker(Waker::noop());
    if repoll {
        transport.pause_send(0);
        let before =
            ON_ENCODING.with(|slot| slot.during(|| {}, || current.as_mut().poll(&mut context)));
        assert!(before.is_pending());
        assert!(transport.paused_send_is_waiting(0));
        assert!(ON_ENCODING.with(ScopedAction::is_empty));
        transport.resume_send();
    }
    let fired = Rc::new(Cell::new(0));
    let count = fired.clone();
    let hook = if repoll {
        &ON_PARKED_POLL
    } else {
        &ON_ENCODING
    };
    let result = hook.with(|slot| {
        slot.during(
            move || {
                count.set(count.get() + 1);
                drop(side);
            },
            || current.as_mut().poll(&mut context),
        )
    });
    drop(current);
    assert_eq!(fired.get(), 1);
    match scenario {
        Sibling::Completed => {
            assert!(matches!(result, Poll::Ready(Ok(()))), "{result:?}");
            let [mut peer_main, mut peer_side] = peer.par().unwrap();
            assert!(matches!(
                once(peer_side.recv::<Side>()),
                Poll::Ready(Ok(()))
            ));
            assert!(matches!(
                once(peer_main.recv::<Main>()),
                Poll::Ready(Ok(()))
            ));
            assert!(transport.queue_is_empty());
        }
        _ => {
            let Poll::Ready(Err(error)) = result else {
                panic!("unexpected send result: {result:?}")
            };
            assert!(
                format!("{error:?}").contains("EndpointDropped"),
                "{error:?}"
            );
            assert!(transport.queue_is_empty());
        }
    }
    drop(main);
    drop(peer);
}

macro_rules! check_sibling {
    ($module:ident, $scenario:ident) => {
        mod $module {
            use super::{Sibling, check};
            #[test]
            fn direct_first_poll() {
                check(Sibling::$scenario, false, false);
            }
            #[test]
            fn direct_repoll() {
                check(Sibling::$scenario, false, true);
            }
            #[test]
            fn offered_first_poll() {
                check(Sibling::$scenario, true, false);
            }
            #[test]
            fn offered_repoll() {
                check(Sibling::$scenario, true, true);
            }
        }
    };
}

check_sibling!(completed_sibling, Completed);
check_sibling!(unfinished_sibling, Unfinished);
check_sibling!(forgotten_sibling_send, ForgottenSend);
check_sibling!(forgotten_sibling_offer, ForgottenOffer);
