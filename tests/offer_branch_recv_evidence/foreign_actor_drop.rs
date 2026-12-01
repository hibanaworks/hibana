//! Public-API positive control: an outer callback protects its actor, not all actors.
use super::scoped_action::ScopedAction;
use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use hibana::{
    g::{self, Msg},
    runtime::{
        SessionKitStorage,
        ids::SessionId,
        program::project,
        transport::{Outgoing, PortOpen, ReceivedFrame, Transport, TransportError},
    },
};
use std::cell::RefCell;
use std::rc::Rc;

const ACTIVE: u32 = 63201;
const FOREIGN: u32 = 63202;

struct TrackedHandle {
    session: u32,
    role: u8,
    drops: Rc<RefCell<Vec<(u32, u8)>>>,
}
impl Drop for TrackedHandle {
    fn drop(&mut self) {
        self.drops.borrow_mut().push((self.session, self.role));
    }
}
struct Carrier {
    callback: Rc<ScopedAction>,
    drops: Rc<RefCell<Vec<(u32, u8)>>>,
}
impl Transport for Carrier {
    type Tx<'a> = TrackedHandle;
    type Rx<'a> = TrackedHandle;
    fn open<'a>(&'a self, port: PortOpen) -> (Self::Tx<'a>, Self::Rx<'a>) {
        let make = || TrackedHandle {
            session: port.session_id().raw(),
            role: port.local_role(),
            drops: self.drops.clone(),
        };
        (make(), make())
    }
    fn poll_send<'f>(
        &self,
        _: &mut Self::Tx<'_>,
        _: Outgoing<'f>,
        _: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        Poll::Pending
    }
    fn cancel_send(&self, _: &mut Self::Tx<'_>) {}
    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Self::Rx<'_>,
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        if rx.session == ACTIVE {
            self.callback.fire();
        }
        Poll::Pending
    }
    fn requeue<'a>(&self, _: &mut Self::Rx<'a>) -> Result<(), TransportError> {
        Ok(())
    }
}
fn count(log: &RefCell<Vec<(u32, u8)>>, session: u32) -> usize {
    log.borrow().iter().filter(|(id, _)| *id == session).count()
}

#[test]
fn callback_can_destroy_an_independent_actor_without_destroying_the_borrowed_actor() {
    type Message = Msg<7, u32>;
    let source = g::send::<0, 1, Message>();
    let receive_role = project::<1>(&source);
    let foreign_role = project::<0>(&source);
    let callback = Rc::new(ScopedAction::default());
    let drops = Rc::new(RefCell::new(Vec::new()));
    let mut slab = [0u8; 32768];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(
            &mut slab,
            Carrier {
                callback: callback.clone(),
                drops: drops.clone(),
            },
        )
        .unwrap();
    let mut active = rv.enter(SessionId::new(ACTIVE), &receive_role).unwrap();
    let foreign = rv.enter(SessionId::new(FOREIGN), &foreign_role).unwrap();
    callback.during(
        || {
            assert_eq!(count(&drops, ACTIVE), 0);
            assert_eq!(count(&drops, FOREIGN), 0);
            drop(foreign);
            assert_eq!(
                count(&drops, FOREIGN),
                2,
                "the unrelated actor's Tx and Rx are destroyed before the callback returns"
            );
            assert_eq!(
                count(&drops, ACTIVE),
                0,
                "the active actor's transport handles remain live across that nested Drop"
            );
        },
        || {
            let mut receive = pin!(active.recv::<Message>());
            assert!(
                receive
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending()
            );
        },
    );
    assert!(callback.is_empty());
    assert_eq!(count(&drops, ACTIVE), 0);
    {
        let mut next = pin!(active.recv::<Message>());
        assert!(
            next.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending(),
            "a fault in the unrelated session must not prevent the active actor's next poll"
        );
    }
    drop(active);
    assert_eq!(count(&drops, ACTIVE), 2);
    assert_eq!(count(&drops, FOREIGN), 2);
}
