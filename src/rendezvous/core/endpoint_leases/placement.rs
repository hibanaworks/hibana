use super::{Rendezvous, Transport};
use crate::session::cluster::error::ResourceScope;

pub(in crate::rendezvous::core) fn endpoint_offset_in_gap(
    base: usize,
    gap_start: usize,
    gap_end: usize,
    bytes: usize,
    align: usize,
) -> Option<usize> {
    if !align.is_power_of_two() {
        crate::invariant();
    }
    let unaligned = base.checked_add(gap_end.checked_sub(bytes)?)?;
    let offset = (unaligned & !(align - 1)).checked_sub(base)?;
    if offset < gap_start {
        return None;
    }
    Some(offset)
}

impl<'rv, 'cfg, T: Transport> Rendezvous<'rv, 'cfg, T>
where
    'cfg: 'rv,
{
    pub(super) fn plan_endpoint_lease_offset(
        &self,
        bytes: usize,
        align: usize,
        floor: usize,
    ) -> Result<usize, ResourceScope> {
        let (slab_ptr, slab_len) = self.slab_ptr_and_len();
        let base = slab_ptr as usize;
        let mut candidate_end = slab_len;
        loop {
            let occupied = self.last_occupied_range(candidate_end);
            let gap_start = occupied.as_ref().map_or(floor, |span| span.end);
            if let Some(offset) =
                endpoint_offset_in_gap(base, gap_start, candidate_end, bytes, align)
                && offset >= floor
            {
                return Ok(offset);
            }
            let Some(previous) = occupied else {
                return Err(ResourceScope::EndpointLease);
            };
            candidate_end = previous.start;
        }
    }
}
