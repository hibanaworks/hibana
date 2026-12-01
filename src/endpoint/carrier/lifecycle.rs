use super::{EndpointHandle, NonNull};
use crate::{
    endpoint::kernel::{PublicSlotOwnership, ResidentActor},
    rendezvous::core::{EndpointLeaseId, EndpointOperationLease},
    session::{cluster::core::SessionCluster, types::RendezvousId},
    transport::Transport,
};

/// Releases the published allocation only after the actor and any access lease
/// are gone, including when a callback unwinds while dropping the actor.
struct PublishedSlot<'r, T: Transport> {
    cluster: &'r SessionCluster<'r, T>,
    rendezvous: RendezvousId,
    slot: EndpointLeaseId,
    generation: u32,
}

impl<T: Transport> Drop for PublishedSlot<'_, T> {
    fn drop(&mut self) {
        self.cluster.release_public_endpoint_slot_owned(
            self.rendezvous,
            self.slot,
            self.generation,
        );
    }
}

/// The transport borrow outlives the actor. This field follows the lease in
/// ClosingViews, so notifications always run after access has been restored.
struct WakeAfterClose<'r, T: Transport>(Option<&'r T>);

impl<T: Transport> Drop for WakeAfterClose<'_, T> {
    fn drop(&mut self) {
        if let Some(transport) = self.0 {
            transport.wake_resolved_receivers();
        }
    }
}

/// Only the outermost view destructor may destroy the actor. A callback may
/// drop the last sibling after the cursor borrow ends but before the outer
/// drain returns (for example, from a displaced waker's destructor).
struct ClosingViews<'r, T: Transport> {
    actor: NonNull<ResidentActor<'r, T>>,
    lease: Option<EndpointOperationLease<'r>>,
    _wake: WakeAfterClose<'r, T>,
    drain_interrupted: bool,
}

impl<T: Transport> Drop for ClosingViews<'_, T> {
    fn drop(&mut self) {
        // SAFETY: the outer destructor retains the original allocation until
        // this guard completes. Nested destructors can only queue their views.
        let actor = unsafe { self.actor.as_ref() };
        // The interrupted callback may already have queued another view. Its
        // projection and terminal fault must be evaluated with the published
        // generation, before sealing the actor disables that lookup.
        if self.drain_interrupted {
            actor.drain_retirements();
        }
        if actor.context.live_views.get() != 0 || actor.progress.try_borrow_mut().is_err() {
            actor.context.closing_views.set(false);
            return;
        }
        let context = &actor.context;
        let generation = context.public_generation.replace(0);
        let was_owned = context
            .public_slot_ownership
            .replace(PublicSlotOwnership::Borrowed);
        let _slot = (was_owned == PublicSlotOwnership::Owned).then(|| PublishedSlot {
            cluster: context.session.cluster(),
            rendezvous: context.public_rv,
            slot: context.public_slot,
            generation,
        });
        // Locals drop in reverse order. Keep the lease through all user
        // callbacks, then restore access before returning the published slot.
        let _lease = self.lease.take();
        // SAFETY: no issued view or active cursor borrow remains. The actor
        // owns final I/O cleanup, even if the preceding retirement unwound.
        unsafe { core::ptr::drop_in_place(self.actor.as_ptr()) };
    }
}

impl<'cfg, T> crate::runtime::SessionKit<'cfg, T>
where
    T: crate::transport::Transport + 'cfg,
{
    /// Queue the release without running user code. The next lease holder
    /// drains the record before it can reuse this slot.
    pub(super) unsafe fn defer_public_release_raw(
        ptr: NonNull<()>,
        handle: super::OperationHandle,
    ) -> bool {
        // SAFETY: the owner of the operation retains its issued view. Only its
        // pinned retirement record is updated, even during callback unwind.
        unsafe {
            let Some(actor) = Self::resident_actor_from_header::<'cfg>(ptr, handle.endpoint) else {
                return false;
            };
            let role = ptr.cast::<super::KernelEndpointHeader>().as_ref().role();
            let view = crate::invariant_some(actor.views.get(role));
            actor.defer_operation(
                view,
                handle.region,
                crate::endpoint::kernel::OperationRetirement::Release,
            );
        }
        true
    }

    pub(super) unsafe fn release_public_operation_raw(
        ptr: NonNull<()>,
        handle: super::OperationHandle,
    ) {
        // SAFETY: the future or preview retains its view for this release.
        unsafe {
            if Self::defer_public_release_raw(ptr, handle) {
                Self::with_public_endpoint_mut::<'cfg, _>(ptr, handle, (), |_| ());
            }
        }
    }

    pub(super) unsafe fn drop_public_endpoint_raw(ptr: NonNull<()>, handle: EndpointHandle) {
        let Some(actor) = (/* SAFETY: validate the immutable header and live generation before accessing the resident allocation. */unsafe { Self::resident_actor_from_header::<'cfg>(ptr, handle) })
        else {
            return;
        };
        // Keep the original allocation provenance for final destruction.
        // A pointer reconstructed from `&ResidentActor` cannot authorize Drop's
        // unique borrow over the immutable prefix of that allocation.
        let actor_ptr = unsafe {
            ptr.cast::<crate::endpoint::carrier::KernelEndpointHeader>()
                .as_ref()
                .actor()
                .cast::<crate::endpoint::kernel::ResidentActor<'cfg, T>>()
        };
        let operation_lease = actor.context.try_operation_lease();
        // When a nested drop cannot acquire the lease, its owning outer call
        // drains notifications. Keep the transport borrow independent of actor
        // storage which can be destroyed below.
        let notify = (T::NOTIFY_RECV_RESOLUTION && operation_lease.is_some())
            .then(|| actor.context.session.rendezvous().transport());
        // SAFETY: immutable header validation above established this role.
        let role = unsafe {
            ptr.cast::<crate::endpoint::carrier::KernelEndpointHeader>()
                .as_ref()
        }
        .role();
        let view = crate::invariant_some(actor.views.get(role));
        actor.retire_view(view);
        if actor.context.closing_views.replace(true) {
            return;
        }
        let mut closing = ClosingViews {
            actor: actor_ptr,
            lease: operation_lease,
            _wake: WakeAfterClose(notify),
            drain_interrupted: true,
        };
        // A callback under a sibling's cursor can only enqueue. The entry
        // owning that cursor drains the queue when its borrow ends.
        actor.drain_retirements();
        closing.drain_interrupted = false;
        drop(closing);
    }
}
