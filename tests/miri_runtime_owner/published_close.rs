use super::*;
use std::cell::RefCell;

#[derive(Default)]
struct Ledger {
    next: Cell<usize>,
    dropped: RefCell<Vec<usize>>,
    interrupt: Cell<Option<usize>>,
    notifications: Cell<usize>,
}

struct Handle {
    id: usize,
    ledger: Rc<Ledger>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.ledger.dropped.borrow_mut().push(self.id);
        if self.ledger.interrupt.get() == Some(self.id) {
            self.ledger.interrupt.set(None);
            panic!("one interrupted public close");
        }
    }
}

struct Carrier(Rc<Ledger>, hibana::runtime::transport::EndpointBinding);

impl Transport for Carrier {
    type Tx<'a> = Handle;
    type Rx<'a> = Handle;

    const NOTIFY_RECV_RESOLUTION: bool = true;
    fn wake_resolved_receivers(&self) {
        self.0.notifications.set(self.0.notifications.get() + 1);
    }
    fn initial_endpoint_binding(
        &self,
        _: SessionId,
        role: u8,
    ) -> Option<&hibana::runtime::transport::EndpointBinding> {
        (role == 10).then_some(&self.1)
    }
    fn open<'a>(&'a self, _: PortOpen) -> (Handle, Handle) {
        let handle = || {
            let id = self.0.next.get();
            self.0.next.set(id + 1);
            Handle {
                id,
                ledger: self.0.clone(),
            }
        };
        (handle(), handle())
    }
    fn poll_send<'f>(
        &self,
        _: &mut Handle,
        _: Outgoing<'f>,
        _: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        Poll::Pending
    }
    fn cancel_send(&self, _: &mut Handle) {}
    fn requeue<'a>(&self, _: &mut Handle) -> Result<(), TransportError> {
        Ok(())
    }
    fn poll_recv<'a>(
        &'a self,
        _: &'a mut Handle,
        _: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        Poll::Pending
    }
}

fn check(panic_id: usize, issue_sibling: bool, sibling_first: bool) {
    type Loan<'r> = Msg<2, hibana::Endpoint<'r, 10>>;
    let source = g::seq(
        g::par(
            g::send::<2, 0, Msg<1, u32>>(),
            g::send::<3, 10, Msg<1, u32>>(),
        ),
        g::send::<0, 1, Loan>(),
    );
    let root_role = project::<0>(&source);
    let sibling_role = project::<10>(&source);
    let ledger = Rc::new(Ledger::default());
    let mut slab = [0; 32768];
    let mut storage = SessionKitStorage::uninit();
    // SAFETY: this test owns the sole binding for its local role-10 resource.
    let binding = unsafe { hibana::runtime::transport::EndpointBinding::new() };
    let rv = storage
        .init()
        .rendezvous(&mut slab, Carrier(ledger.clone(), binding))
        .unwrap();
    let sid = SessionId::new(1801);
    let root = rv.enter(sid, &root_role).unwrap();
    let sibling = issue_sibling.then(|| rv.enter(sid, &sibling_role).unwrap());
    assert_eq!(ledger.next.get(), 6);
    ledger.interrupt.set(Some(panic_id));
    let before = ledger.notifications.get();
    let close = |f: &mut dyn FnMut()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    let mut root = Some(root);
    let mut sibling = sibling;
    let mut close_root = || drop(root.take());
    let mut close_sibling = || drop(sibling.take());
    let (first, second) = if sibling_first {
        (close(&mut close_sibling), close(&mut close_root))
    } else {
        (close(&mut close_root), close(&mut close_sibling))
    };
    let errors: Vec<_> = [first, second]
        .into_iter()
        .filter_map(Result::err)
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].downcast_ref::<&str>(),
        Some(&"one interrupted public close")
    );
    assert_eq!(
        ledger.notifications.get() - before,
        1 + usize::from(issue_sibling)
    );
    let mut retired = ledger.dropped.borrow().clone();
    retired.sort_unstable();
    assert_eq!(retired, (0..6).collect::<Vec<_>>());
    let next = rv
        .enter(sid, &root_role)
        .expect("same session and role must be reusable");
    drop(next);
    let mut all = ledger.dropped.borrow().clone();
    all.sort_unstable();
    assert_eq!(all, (0..12).collect::<Vec<_>>());
}

#[test]
fn published_close_recovers_each_handle_and_reuses_its_slot() {
    for id in 0..6 {
        check(id, false, false);
        check(id, true, false);
        check(id, true, true);
    }
}
