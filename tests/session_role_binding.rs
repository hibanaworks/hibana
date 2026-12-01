#![forbid(unsafe_code)]

#[path = "../examples/support/in_memory.rs"]
mod in_memory;

use hibana::{
    g::{self, Msg},
    runtime::{SessionKitStorage, ids::SessionId, program::project},
};
use in_memory::InMemoryTransport;
use std::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

fn ready<F: Future>(future: F) -> F::Output {
    match pin!(future)
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("the example carrier has data at this point"),
    }
}

#[test]
fn a_run_grants_each_role_once_across_runtime_instances() {
    type Data = Msg<7, u32>;
    let protocol = g::send::<0, 1, Data>();
    let source = project::<0>(&protocol);
    let sink = project::<1>(&protocol);
    let network = InMemoryTransport::new([]);
    let (mut x, mut y) = ([0u8; 32768], [0u8; 32768]);
    let (mut sx, mut sy) = (SessionKitStorage::uninit(), SessionKitStorage::uninit());
    let a = sx.init().rendezvous(&mut x, network.clone()).unwrap();
    let b = sy.init().rendezvous(&mut y, network).unwrap();
    let id = SessionId::new(91);
    let mut tx = a.enter(id, &source).unwrap();
    let mut rx = b.enter(id, &sink).unwrap();
    assert!(b.enter(id, &source).is_err());
    assert!(a.enter(id, &sink).is_err());
    ready(tx.send::<Data>(&11)).unwrap();
    assert_eq!(ready(rx.recv::<Data>()).unwrap(), 11);
    drop(tx);
    drop(rx);
    assert!(b.enter(id, &source).is_err());
    assert!(a.enter(id, &sink).is_err());
    let other = SessionId::new(92);
    let mut tx = b.enter(other, &source).unwrap();
    let mut rx = a.enter(other, &sink).unwrap();
    ready(tx.send::<Data>(&22)).unwrap();
    assert_eq!(ready(rx.recv::<Data>()).unwrap(), 22);
}

#[test]
fn unpublished_role_reservation_is_returned_on_attach_error() {
    let protocol = g::send::<0, 1, Msg<7, u32>>();
    let mismatch = g::send::<0, 1, Msg<8, u32>>();
    let network = InMemoryTransport::new([]);
    let (mut x, mut y) = ([0u8; 32768], [0u8; 32768]);
    let (mut sx, mut sy) = (SessionKitStorage::uninit(), SessionKitStorage::uninit());
    let a = sx.init().rendezvous(&mut x, network.clone()).unwrap();
    let b = sy.init().rendezvous(&mut y, network).unwrap();
    let id = SessionId::new(91);
    let _rx = a.enter(id, &project::<1>(&protocol)).unwrap();
    assert!(a.enter(id, &project::<0>(&mismatch)).is_err());
    let _tx = b.enter(id, &project::<0>(&protocol)).unwrap();
}

#[test]
fn a_fresh_network_can_allocate_the_same_session_and_role() {
    let protocol = g::send::<0, 1, Msg<7, u32>>();
    let source = project::<0>(&protocol);
    let (mut x, mut y) = ([0u8; 32768], [0u8; 32768]);
    let (mut sx, mut sy) = (SessionKitStorage::uninit(), SessionKitStorage::uninit());
    let a = sx
        .init()
        .rendezvous(&mut x, InMemoryTransport::new([]))
        .unwrap();
    let b = sy
        .init()
        .rendezvous(&mut y, InMemoryTransport::new([]))
        .unwrap();
    let id = SessionId::new(91);
    let _first = a.enter(id, &source).unwrap();
    let _second = b.enter(id, &source).unwrap();
}
