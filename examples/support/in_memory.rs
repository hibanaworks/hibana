//! Host-only carrier for the runnable example.
//!
//! Production deployments replace this module with their own `Transport`.

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::{Rc, Weak},
    task::{Context, Poll, Waker},
    vec::Vec,
};

use hibana::runtime::{
    ids::SessionId,
    transport::{
        EndpointBinding, FrameDisposition, FrameHeader, FrameResolution, Outgoing, PortOpen,
        ReceivedFrame, SessionRoleBinding, Transport, TransportError,
    },
    wire::Payload,
};

#[derive(Clone)]
pub(crate) struct InMemoryTransport {
    network: Rc<Network>,
}

struct Network {
    state: RefCell<State>,
    role_bindings: RefCell<BTreeMap<(u32, u8), Rc<SessionRoleBinding>>>,
    initial_bindings: Vec<((SessionId, u8), EndpointBinding)>,
}

struct RoleBindingHandle<'a> {
    network: &'a Network,
    key: (u32, u8),
    binding: Rc<SessionRoleBinding>,
}

impl core::ops::Deref for RoleBindingHandle<'_> {
    type Target = SessionRoleBinding;
    fn deref(&self) -> &Self::Target {
        &self.binding
    }
}

impl Drop for RoleBindingHandle<'_> {
    fn drop(&mut self) {
        // The map and this handle are the final references. An unused key can
        // disappear; published bindings must survive for this network's run.
        if Rc::strong_count(&self.binding) == 2 && self.binding.is_available() {
            self.network.role_bindings.borrow_mut().remove(&self.key);
        }
    }
}

impl InMemoryTransport {
    #[cfg(all(test, hibana_repo_tests, hibana_profile))]
    pub(crate) fn queue_is_empty(&self) -> bool {
        self.network
            .state
            .borrow()
            .frames
            .iter()
            .all(|slot| slot.gate() != Some(Gate::Ready))
    }

    pub(crate) fn new(
        bindings: impl IntoIterator<Item = ((SessionId, u8), EndpointBinding)>,
    ) -> Self {
        Self {
            network: Rc::new(Network {
                state: RefCell::new(State::default()),
                role_bindings: RefCell::new(BTreeMap::new()),
                initial_bindings: bindings.into_iter().collect(),
            }),
        }
    }
}

#[derive(Default)]
struct State {
    frames: VecDeque<FrameSlot>,
    waiters: Vec<Waiter>,
}

// Keep an outstanding preview's original position. Different handles may
// preview the same inbox and requeue in any order.
enum FrameSlot {
    Ready(Rc<Frame>),
    Previewed(Rc<Frame>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate {
    Ready,
    Held,
    Failed,
}

impl FrameSlot {
    fn frame(&self) -> &Rc<Frame> {
        match self {
            Self::Ready(f) | Self::Previewed(f) => f,
        }
    }

    fn gate(&self) -> Option<Gate> {
        match self {
            Self::Ready(_) => Some(Gate::Ready),
            Self::Previewed(f) => match f.resolved.disposition() {
                FrameDisposition::Committed => None,
                FrameDisposition::Discarded => Some(Gate::Failed),
                FrameDisposition::Unobserved if Rc::strong_count(f) == 1 => None,
                // The old handle vanished with an unresolved core preview.
                // This exact frame was never committed. Return its original slot.
                FrameDisposition::Previewed if Rc::strong_count(f) == 1 => Some(Gate::Ready),
                _ => Some(Gate::Held),
            },
        }
    }
    fn state_for(&self, session: SessionId, lane: u8, role: u8) -> Option<Gate> {
        let f = self.frame();
        if f.session == session && f.lane == lane && f.target == role {
            self.gate()
        } else {
            None
        }
    }
}

impl State {
    fn take_for(&mut self, rx: &Rx) -> Result<Option<Rc<Frame>>, TransportError> {
        self.frames.retain(|slot| slot.gate().is_some());
        for slot in &mut self.frames {
            match slot.state_for(rx.session, rx.lane, rx.local_role) {
                None => {}
                Some(Gate::Held) => return Ok(None),
                Some(Gate::Failed) => return Err(TransportError::Failed),
                Some(Gate::Ready) => {
                    let frame = Rc::clone(slot.frame());
                    *slot = FrameSlot::Previewed(Rc::clone(&frame));
                    return Ok(Some(frame));
                }
            }
        }
        Ok(None)
    }
}

struct Frame {
    session: SessionId,
    lane: u8,
    source: u8,
    target: u8,
    label: u16,
    payload: Vec<u8>,
    resolved: FrameResolution,
}

impl Frame {
    fn received(&self) -> ReceivedFrame<'_> {
        let session = self.session.raw().to_be_bytes();
        let label = self.label.to_be_bytes();
        let header = FrameHeader::from_bytes([
            session[0],
            session[1],
            session[2],
            session[3],
            self.lane,
            self.source,
            self.target,
            label[0],
            label[1],
        ]);
        ReceivedFrame::framed(header, Payload::new(&self.payload)).with_resolution(&self.resolved)
    }
}

struct Waiter {
    session: SessionId,
    lane: u8,
    local_role: u8,
    owner: Weak<()>,
    waker: Waker,
}

impl Waiter {
    fn is_for_rx(&self, rx: &Rx) -> bool {
        self.owner.ptr_eq(&Rc::downgrade(&rx.identity))
    }
}

pub(crate) struct Tx {
    session: SessionId,
    lane: u8,
    local_role: u8,
}

pub(crate) struct Rx {
    session: SessionId,
    lane: u8,
    local_role: u8,
    current: Option<Rc<Frame>>,
    identity: Rc<()>,
}

impl Transport for InMemoryTransport {
    type Tx<'a> = Tx;
    type Rx<'a> = Rx;

    const NOTIFY_RECV_RESOLUTION: bool = true;

    fn wake_resolved_receivers(&self) {
        let candidates: Vec<_> = {
            let state = self.network.state.borrow();
            state.waiters.iter().map(|w| w.owner.clone()).collect()
        };
        for candidate in candidates {
            let action = {
                let mut state = self.network.state.borrow_mut();
                let Some(i) = state
                    .waiters
                    .iter()
                    .position(|w| w.owner.ptr_eq(&candidate))
                else {
                    continue;
                };
                let w = &state.waiters[i];
                if w.owner.strong_count() == 0 {
                    Some((false, state.waiters.swap_remove(i).waker))
                } else if matches!(
                    state
                        .frames
                        .iter()
                        .find_map(|s| s.state_for(w.session, w.lane, w.local_role)),
                    Some(Gate::Ready | Gate::Failed)
                ) {
                    Some((true, state.waiters.swap_remove(i).waker))
                } else {
                    None
                }
            };
            if let Some((wake, w)) = action {
                if wake {
                    w.wake();
                } else {
                    drop(w);
                }
            }
        }
    }

    fn session_role_binding(
        &self,
        session: SessionId,
        role: u8,
    ) -> Option<impl core::ops::Deref<Target = SessionRoleBinding> + '_> {
        let key = (session.raw(), role);
        let binding = Rc::clone(
            self.network
                .role_bindings
                .borrow_mut()
                .entry(key)
                .or_default(),
        );
        Some(RoleBindingHandle {
            network: &self.network,
            key,
            binding,
        })
    }

    fn initial_endpoint_binding(&self, session: SessionId, role: u8) -> Option<&EndpointBinding> {
        self.network
            .initial_bindings
            .iter()
            .find_map(|(key, binding)| (*key == (session, role)).then_some(binding))
    }

    fn open(&self, port: PortOpen) -> (Self::Tx<'_>, Self::Rx<'_>) {
        let session = port.session_id();
        let lane = port.lane();
        let local_role = port.local_role();
        (
            Tx {
                session,
                lane,
                local_role,
            },
            Rx {
                session,
                lane,
                local_role,
                current: None,
                identity: Rc::new(()),
            },
        )
    }

    fn poll_send<'f>(
        &self,
        tx: &mut Self::Tx<'_>,
        outgoing: Outgoing<'f>,
        _context: &mut Context<'_>,
    ) -> Poll<Result<(), TransportError>> {
        if outgoing.lane() != tx.lane {
            return Poll::Ready(Err(TransportError::Failed));
        }
        let frame = Frame {
            session: tx.session,
            lane: tx.lane,
            source: tx.local_role,
            target: outgoing.target_role(),
            label: outgoing.frame_label().raw(),
            payload: outgoing.payload().as_bytes().to_vec(),
            resolved: FrameResolution::new(),
        };
        {
            let mut state = self.network.state.borrow_mut();
            if state.frames.iter().any(|slot| {
                slot.state_for(frame.session, frame.lane, frame.target) == Some(Gate::Failed)
            }) {
                return Poll::Ready(Err(TransportError::Failed));
            }
            state.frames.push_back(FrameSlot::Ready(Rc::new(frame)));
        }
        self.wake_resolved_receivers();
        Poll::Ready(Ok(()))
    }

    fn cancel_send(&self, _tx: &mut Self::Tx<'_>) {
        // Sends complete atomically and never retain pending payload state.
    }

    fn poll_recv<'a>(
        &'a self,
        rx: &'a mut Self::Rx<'_>,
        context: &mut Context<'_>,
    ) -> Poll<Result<ReceivedFrame<'a>, TransportError>> {
        rx.current = None;
        let first = self.network.state.borrow_mut().take_for(rx);
        let frame = if !matches!(first, Ok(None)) {
            first
        } else {
            // Waker clone/drop may run user code on this same thread. Recheck
            // for a frame after cloning, before registering the waiter.
            let next_waker = context.waker().clone();
            let mut state = self.network.state.borrow_mut();
            let frame = state.take_for(rx);
            let unused = if !matches!(frame, Ok(None)) {
                Some(next_waker)
            } else if let Some(waiter) =
                state.waiters.iter_mut().find(|waiter| waiter.is_for_rx(rx))
            {
                Some(std::mem::replace(&mut waiter.waker, next_waker))
            } else {
                state.waiters.push(Waiter {
                    session: rx.session,
                    lane: rx.lane,
                    local_role: rx.local_role,
                    owner: Rc::downgrade(&rx.identity),
                    waker: next_waker,
                });
                None
            };
            drop(state);
            drop(unused);
            frame
        };
        match frame {
            Ok(Some(frame)) => {
                rx.current = Some(frame);
                Poll::Ready(Ok(rx.current.as_ref().expect("stored frame").received()))
            }
            Ok(None) => Poll::Pending,
            Err(error) => Poll::Ready(Err(error)),
        }
    }

    fn requeue(&self, rx: &mut Self::Rx<'_>) -> Result<(), TransportError> {
        let frame = rx.current.as_ref().ok_or(TransportError::Failed)?;
        if matches!(
            frame.resolved.disposition(),
            FrameDisposition::Committed | FrameDisposition::Discarded
        ) {
            return Err(TransportError::Failed);
        }

        {
            let mut state = self.network.state.borrow_mut();
            let index = state
                .frames
                .iter()
                .position(|slot| matches!(slot, FrameSlot::Previewed(id) if Rc::ptr_eq(id,frame)))
                .ok_or(TransportError::Failed)?;
            state.frames[index] =
                FrameSlot::Ready(rx.current.take().expect("checked current frame"));
        }
        self.wake_resolved_receivers();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unused_role_bindings_do_not_accumulate() {
        use super::*;
        let network = InMemoryTransport::new([]);
        for raw in 0..64 {
            let sid = SessionId::new(raw);
            let first = network.session_role_binding(sid, 0).unwrap();
            let second = network.session_role_binding(sid, 0).unwrap();
            assert!(core::ptr::eq(&*first, &*second));
            drop(first);
            assert_eq!(network.network.role_bindings.borrow().len(), 1);
            drop(second);
            assert!(network.network.role_bindings.borrow().is_empty());
        }
    }

    #[test]
    fn requeued_frame_wakes_the_waiting_replacement_receiver() {
        use super::*;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use std::task::Wake;

        struct CountWake(AtomicUsize);

        impl Wake for CountWake {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }

        let network = InMemoryTransport::new([]);
        let session = SessionId::new(1);
        let mut previous = Rx {
            session,
            lane: 0,
            local_role: 2,
            current: None,
            identity: Rc::new(()),
        };
        network
            .network
            .state
            .borrow_mut()
            .frames
            .push_back(FrameSlot::Ready(Rc::new(Frame {
                session,
                lane: 0,
                source: 3,
                target: 2,
                label: 0,
                payload: std::vec![7],
                resolved: FrameResolution::new(),
            })));
        assert!(
            network
                .poll_recv(&mut previous, &mut Context::from_waker(Waker::noop()))
                .is_ready()
        );
        let mut replacement = Rx {
            session,
            lane: 0,
            local_role: 2,
            current: None,
            identity: Rc::new(()),
        };
        let wake = Arc::new(CountWake(AtomicUsize::new(0)));
        let waker = Waker::from(wake.clone());
        let mut context = Context::from_waker(&waker);
        assert!(
            network
                .poll_recv(&mut replacement, &mut context)
                .is_pending()
        );
        network.requeue(&mut previous).unwrap();
        assert!(previous.current.is_none());
        assert_eq!(wake.0.load(Ordering::Relaxed), 1);
        assert!(matches!(
            network.poll_recv(&mut replacement, &mut context),
            Poll::Ready(Ok(_))
        ));
        assert_eq!(replacement.current.as_ref().unwrap().payload, [7]);
    }
}
