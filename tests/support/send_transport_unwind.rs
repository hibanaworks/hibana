#![forbid(unsafe_code)]
use core::{
    cell::{Cell, RefCell},
    future::Future,
    pin::Pin,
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
enum Cut {
    BeforeDelivery,
    AfterDelivery,
    Normal,
}

struct Observed {
    cut: Cell<Cut>,
    pending: Cell<bool>,
    cancel_panics: Cell<bool>,
    calls: Cell<usize>,
    cancels: Cell<usize>,
    unwind_callbacks: Cell<usize>,
    deliveries: RefCell<Vec<Vec<u8>>>,
}
impl Observed {
    fn callbacks(&self) {
        if std::thread::panicking() {
            self.unwind_callbacks.set(self.unwind_callbacks.get() + 1);
        }
    }
}
struct Link(Rc<Observed>);
impl Transport for Link {
    const NOTIFY_RECV_RESOLUTION: bool = true;
    type Tx<'a> = ();
    type Rx<'a> = ();
    fn open(&self, _: PortOpen) -> ((), ()) {
        ((), ())
    }
    fn poll_send(
        &self,
        _: &mut (),
        frame: Outgoing<'_>,
        _: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        self.0.callbacks();
        self.0.calls.set(self.0.calls.get() + 1);
        if self.0.pending.replace(false) {
            return Poll::Pending;
        }
        let cut = self.0.cut.replace(Cut::Normal);
        if cut == Cut::BeforeDelivery {
            panic!("interrupted transport");
        }
        self.0
            .deliveries
            .borrow_mut()
            .push(frame.payload().as_bytes().to_vec());
        if cut == Cut::AfterDelivery {
            panic!("interrupted transport");
        }
        Poll::Ready(Ok(()))
    }
    fn cancel_send(&self, _: &mut ()) {
        self.0.callbacks();
        self.0.cancels.set(self.0.cancels.get() + 1);
        if self.0.cancel_panics.replace(false) {
            panic!("interrupted cancellation");
        }
    }
    fn poll_recv<'a>(
        &'a self,
        _: &'a mut (),
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        Poll::Pending
    }
    fn requeue(&self, _: &mut ()) -> Result<(), TransportError> {
        Ok(())
    }
    fn wake_resolved_receivers(&self) {
        self.0.callbacks();
    }
}
fn poll<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}
fn check(cut: Cut, had_pending: bool, poll_interrupted: bool) {
    type M = g::Msg<21, u32>;
    let source = g::send::<0, 1, M>();
    let role = project::<0>(&source);
    let observed = Rc::new(Observed {
        cut: Cell::new(cut),
        pending: Cell::new(had_pending),
        cancel_panics: Cell::new(false),
        calls: Cell::new(0),
        cancels: Cell::new(0),
        unwind_callbacks: Cell::new(0),
        deliveries: RefCell::new(Vec::new()),
    });
    let mut slab = [0u8; 32768];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Link(observed.clone()))
        .unwrap();
    let mut endpoint = rv.enter(SessionId::new(711), &role).unwrap();
    let mut first = Box::pin(endpoint.send::<M>(&29));
    if had_pending {
        assert!(poll(first.as_mut()).is_pending());
    }
    let failure = catch_unwind(AssertUnwindSafe(|| poll(first.as_mut())));
    assert_eq!(
        failure.unwrap_err().downcast_ref::<&str>(),
        Some(&"interrupted transport")
    );
    if poll_interrupted {
        let Poll::Ready(Err(fault)) = poll(first.as_mut()) else {
            panic!("expected session fault");
        };
        assert!(!fault.is_unavailable());
        assert!(format!("{fault:?}").contains("TransportClosed"));
    }
    drop(first);
    let Poll::Ready(Err(fault)) = poll(std::pin::pin!(endpoint.send::<M>(&29))) else {
        panic!("a fresh operation retried an interrupted transport");
    };
    assert!(!fault.is_unavailable());
    assert!(format!("{fault:?}").contains("TransportClosed"));
    assert_eq!(observed.calls.get(), 1 + usize::from(had_pending));
    assert_eq!(
        observed.cancels.get(),
        0,
        "a prior Pending cannot certify the current uncertain poll"
    );
    assert_eq!(observed.unwind_callbacks.get(), 0);
    let count = usize::from(cut == Cut::AfterDelivery);
    assert_eq!(
        *observed.deliveries.borrow(),
        vec![29u32.to_be_bytes().to_vec(); count]
    );
    // The fault belongs solely to session 711. A fresh session on the same
    // rendezvous can park and complete normally with the same transport.
    let mut other = rv.enter(SessionId::new(712), &role).unwrap();
    observed.pending.set(true);
    let mut healthy = std::pin::pin!(other.send::<M>(&42));
    assert!(poll(healthy.as_mut()).is_pending());
    assert!(matches!(poll(healthy.as_mut()), Poll::Ready(Ok(()))));
    assert_eq!(
        observed.deliveries.borrow().last().unwrap(),
        &42u32.to_be_bytes()
    );
    assert_eq!(observed.deliveries.borrow().len(), count + 1);
}

#[test]
fn fresh_or_existing_send_cannot_repeat_an_unconfirmed_external_delivery() {
    for cut in [Cut::BeforeDelivery, Cut::AfterDelivery] {
        for pending in [false, true] {
            for repoll in [false, true] {
                check(cut, pending, repoll);
            }
        }
    }
}

#[test]
fn uncertain_cancel_during_drop_fences_the_original_run_once() {
    type M = g::Msg<21, u32>;
    let source = g::send::<0, 1, M>();
    let role = project::<0>(&source);
    let observed = Rc::new(Observed {
        cut: Cell::new(Cut::Normal),
        pending: Cell::new(true),
        cancel_panics: Cell::new(true),
        calls: Cell::new(0),
        cancels: Cell::new(0),
        unwind_callbacks: Cell::new(0),
        deliveries: RefCell::new(Vec::new()),
    });
    let mut slab = [0u8; 32768];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, Link(observed.clone()))
        .unwrap();
    let mut endpoint = rv.enter(SessionId::new(713), &role).unwrap();
    let mut first = Box::pin(endpoint.send::<M>(&29));
    assert!(poll(first.as_mut()).is_pending());
    let failure = catch_unwind(AssertUnwindSafe(|| drop(first))).unwrap_err();
    assert_eq!(
        failure.downcast_ref::<&str>(),
        Some(&"interrupted cancellation")
    );
    let fresh = poll(std::pin::pin!(endpoint.send::<M>(&42)));
    let Poll::Ready(Err(error)) = fresh else {
        panic!("uncertain cancellation permitted a fresh send: {fresh:?}")
    };
    assert!(format!("{error:?}").contains("TransportClosed"));
    assert_eq!(observed.calls.get(), 1);
    assert_eq!(observed.cancels.get(), 1);
    assert_eq!(observed.unwind_callbacks.get(), 0);
    assert!(observed.deliveries.borrow().is_empty());

    let mut other = rv.enter(SessionId::new(714), &role).unwrap();
    assert!(matches!(
        poll(std::pin::pin!(other.send::<M>(&87))),
        Poll::Ready(Ok(()))
    ));
}

/// A completed Tx owns no staged bytes. Only a known-Pending Tx may be cancelled.
/// The observer runs after a frame has left the transport; its panic is caught
/// outside the public Future, so the poll has not returned a completion receipt.
#[derive(Default)]
struct StageLog {
    delivered: RefCell<Vec<Vec<u8>>>,
    cancellations: Cell<usize>,
    handle_drops: Cell<usize>,
}

struct StagedTx {
    pending: Option<Vec<u8>>,
    log: Rc<StageLog>,
}
impl Drop for StagedTx {
    fn drop(&mut self) {
        self.log.handle_drops.set(self.log.handle_drops.get() + 1);
    }
}

struct StagingLink(Rc<StageLog>);
impl Transport for StagingLink {
    type Tx<'a> = StagedTx;
    type Rx<'a> = ();
    fn open(&self, _: PortOpen) -> (StagedTx, ()) {
        (
            StagedTx {
                pending: None,
                log: self.0.clone(),
            },
            (),
        )
    }

    fn poll_send(
        &self,
        tx: &mut StagedTx,
        outgoing: Outgoing<'_>,
        _: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        match tx.pending.take() {
            None => {
                tx.pending = Some(outgoing.payload().as_bytes().to_vec());
                Poll::Pending
            }
            Some(bytes) => {
                assert_eq!(outgoing.payload().as_bytes(), bytes);
                self.0.delivered.borrow_mut().push(bytes);
                panic!("observer unwound after transport acceptance");
            }
        }
    }

    fn cancel_send(&self, tx: &mut StagedTx) {
        self.0.cancellations.set(self.0.cancellations.get() + 1);
        tx.pending
            .take()
            .expect("Hibana requested cancellation of a completed Tx");
    }
    fn poll_recv<'a>(
        &'a self,
        _: &'a mut (),
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        Poll::Pending
    }
    fn requeue(&self, _: &mut ()) -> Result<(), TransportError> {
        Ok(())
    }
}

fn requires_known_pending(repoll: bool) {
    type M = g::Msg<21, u32>;
    let global = g::send::<0, 1, M>();
    let role = project::<0>(&global);
    let log = Rc::new(StageLog::default());
    {
        let mut slab = [0; 64 * 1024];
        let mut storage = SessionKitStorage::uninit();
        let rv = storage
            .init()
            .rendezvous(&mut slab, StagingLink(log.clone()))
            .unwrap();
        let mut a = rv.enter(SessionId::new(9500), &role).unwrap();
        // A separate run exercises legitimate cancellation of an actual Pending
        // result without relying on a transport that happens to accept no-op cancel.
        let mut ordinary = rv.enter(SessionId::new(9501), &role).unwrap();
        let mut parked = Box::pin(ordinary.send::<M>(&17));
        assert!(poll(parked.as_mut()).is_pending());
        drop(parked);
        assert_eq!(log.cancellations.get(), 1);

        let mut interrupted = Box::pin(a.send::<M>(&29));
        assert!(poll(interrupted.as_mut()).is_pending());
        let panic = catch_unwind(AssertUnwindSafe(|| poll(interrupted.as_mut()))).unwrap_err();
        assert_eq!(
            panic.downcast_ref::<&str>(),
            Some(&"observer unwound after transport acceptance")
        );
        assert_eq!(*log.delivered.borrow(), vec![29u32.to_be_bytes().to_vec()]);
        assert_eq!(log.cancellations.get(), 1);
        if repoll {
            let result = catch_unwind(AssertUnwindSafe(|| poll(interrupted.as_mut())));
            assert!(
                matches!(result, Ok(Poll::Ready(Err(error))) if format!("{error:?}").contains("TransportClosed")),
                "repoll must report the recorded fault without invoking external cancellation"
            );
        }
        let cleanup = catch_unwind(AssertUnwindSafe(|| drop(interrupted)));
        assert!(
            cleanup.is_ok(),
            "Drop tried to cancel an already accepted frame"
        );
        assert_eq!(log.cancellations.get(), 1, "no new receipt of Pending");
        let fresh = poll(std::pin::pin!(a.send::<M>(&42)));
        assert!(
            matches!(fresh, Poll::Ready(Err(error)) if format!("{error:?}").contains("TransportClosed"))
        );
        assert_eq!(*log.delivered.borrow(), vec![29u32.to_be_bytes().to_vec()]);
    }
    assert!(
        log.handle_drops.get() >= 2,
        "both sessions' Tx handles must be released"
    );
}

#[test]
fn lost_receipt_after_pending_drop_skips_cancel_of_consumed_staging() {
    requires_known_pending(false);
}

#[test]
fn lost_receipt_after_pending_repoll_skips_cancel_of_consumed_staging() {
    requires_known_pending(true);
}

#[test]
fn before_transport_unwind_on_repoll_preserves_known_pending_cancellation() {
    use hibana::runtime::tap::{self, TapEvent};
    type M = g::Msg<21, u32>;
    let global = g::send::<0, 1, M>();
    let p0 = project::<0>(&global);
    let log = Rc::new(StageLog::default());
    let trigger = Cell::new(false);
    let observe = |e: TapEvent| {
        if e.id() == tap::SEND_POLL && trigger.replace(false) {
            panic!("before transport");
        }
    };
    let mut slab = [0; 64 * 1024];
    let mut storage = SessionKitStorage::uninit();
    let rv = storage
        .init()
        .rendezvous(&mut slab, StagingLink(log.clone()))
        .unwrap();
    rv.observe(&observe);
    let mut a = rv.enter(SessionId::new(9502), &p0).unwrap();
    let mut f = Box::pin(a.send::<M>(&7));
    assert!(poll(f.as_mut()).is_pending());
    trigger.set(true);
    let e = catch_unwind(AssertUnwindSafe(|| poll(f.as_mut()))).unwrap_err();
    assert_eq!(e.downcast_ref::<&str>(), Some(&"before transport"));
    drop(f);
    assert_eq!(log.cancellations.get(), 1);
    assert!(log.delivered.borrow().is_empty());
}
