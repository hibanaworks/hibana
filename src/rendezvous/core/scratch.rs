//! Shared caller-supplied workspace belongs to the rendezvous, not a wire port.

use super::{Rendezvous, RendezvousAccessState, ScratchLease, Transport};

impl<'rv, 'cfg: 'rv, T: Transport> Rendezvous<'rv, 'cfg, T> {
    pub(crate) fn try_scratch_lease(&self) -> Option<ScratchLease<'_>> {
        ScratchLease::try_acquire(&self.access_state)
    }

    pub(crate) fn require_access_barrier(&self) {
        match self.access_state.get() {
            RendezvousAccessState::RegistryLease
            | RendezvousAccessState::ScratchLease
            | RendezvousAccessState::EndpointOperation(_)
            | RendezvousAccessState::EndpointScratchLease(_) => {}
            RendezvousAccessState::Available => crate::invariant(),
        }
    }

    fn require_scratch_lease(&self, lease: &ScratchLease<'_>) {
        if !lease.authorizes(&self.access_state)
            || !matches!(
                self.access_state.get(),
                RendezvousAccessState::ScratchLease
                    | RendezvousAccessState::EndpointScratchLease(_)
            )
        {
            crate::invariant();
        }
    }

    // Endpoint allocations and parked frames share the high end of the slab.
    pub(super) fn last_occupied_range(&self, end: usize) -> Option<core::ops::Range<usize>> {
        let actors = (0..self.endpoint_lease_slot_count()).filter_map(|index| {
            let slot = crate::invariant_some(self.endpoint_lease_slot_by_index(index));
            if !slot.is_occupied() || slot.len == 0 {
                return None;
            }
            let start = slot.offset as usize;
            Some(start..start + slot.len as usize)
        });
        actors
            .chain(self.send_storage.ranges())
            .filter(|span| span.start < end)
            .max_by_key(|span| span.start)
    }

    fn scratch_range(&self) -> core::ops::Range<usize> {
        let floor = self.image_frontier.get() as usize;
        if self.send_storage.is_empty() {
            return floor..self.endpoint_storage_floor();
        }
        let mut end = self.send_storage.len;
        let mut best = floor..floor;
        loop {
            let previous = self.last_occupied_range(end);
            let start = previous.as_ref().map_or(floor, |span| span.end);
            if end - start >= best.len() {
                best = start..end;
            }
            let Some(previous) = previous else {
                return best;
            };
            end = previous.start;
        }
    }

    pub(crate) fn scratch<'lease>(&self, lease: &'lease mut ScratchLease<'_>) -> &'lease mut [u8] {
        self.require_scratch_lease(lease);
        let span = self.scratch_range();
        // SAFETY: the exclusive scratch lease covers a free gap outside all
        // live sidecars, endpoint storage, and parked send frames.
        unsafe {
            core::slice::from_raw_parts_mut(self.send_storage.base.add(span.start), span.len())
        }
    }

    pub(crate) fn send_scratch<'r, 'lease>(
        &'r self,
        lease: &'lease mut ScratchLease<'_>,
    ) -> super::send_storage::SendScratch<'r, 'lease> {
        super::send_storage::SendScratch {
            store: &self.send_storage,
            bytes: self.scratch(lease),
        }
    }
}
