mod blob_image;
mod event_rows;
pub(crate) use event_rows::RoleLocalDirection;
#[cfg(kani)]
mod kani;
mod lane_image;
mod metadata;
mod operation_index;
pub(crate) use operation_index::OperationIndex;
mod parallel_masks;
mod plan;
mod projection;
pub(crate) use projection::{
    ActorLocalRows, LocalRows, RoleLocalRows, ScopeFacts, retained_route_counts,
};
mod ref_access;
mod retirement;
pub(crate) use ref_access::RoleImageRef;
#[cfg(all(test, hibana_repo_tests))]
mod tests;

#[inline(always)]
const fn decode_binary_route_arm_index(arm: u8) -> Option<usize> {
    if arm <= 1 { Some(arm as usize) } else { None }
}

#[inline(always)]
const fn binary_route_arm_index(arm: u8) -> usize {
    match decode_binary_route_arm_index(arm) {
        Some(index) => index,
        None => crate::invariant(),
    }
}

#[inline(never)]
const fn route_arm_row_index(slot: usize, arm: u8) -> usize {
    let arm = binary_route_arm_index(arm);
    let Some(base) = slot.checked_mul(2) else {
        crate::invariant();
    };
    // The checked doubling leaves the low bit free for the binary arm.
    base | arm
}
