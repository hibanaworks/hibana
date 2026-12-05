use super::{RoleImageRef, invalid_resident_descriptor, validation::ValidationRows};

impl RoleImageRef {
    const fn operation_key_for_step(&self, step: usize) -> u32 {
        let (from, to, label) = self
            .program()
            .event_message(self.local_step_effect(step).dense_ordinal());
        self.local_step_direction(step)
            .operation_index_key(from, to, label)
    }

    const fn operation_step_at(&self, slot: usize) -> usize {
        let count = self.local_step_count();
        if slot >= count {
            invalid_resident_descriptor();
        }
        // The checked route-index base immediately follows this permutation.
        let offset = self.route_index_start as usize - count * 2 + slot * 2;
        let bytes = self.blob.as_slice();
        let step = (bytes[offset] as u16 | (bytes[offset + 1] as u16) << 8) as usize;
        if step >= count {
            invalid_resident_descriptor();
        }
        step
    }

    /// A strictly sorted permutation of all row ordinals is a complete index.
    /// Duplicate, omitted, out-of-range and misordered entries are rejected
    /// before the immutable image can be used by an Endpoint.
    pub(super) const fn validate_operation_index<const E: usize>(&self, rows: &ValidationRows<E>) {
        let mut slot = 0;
        let mut previous_key = 0;
        let mut previous_step = 0;
        while slot < self.local_step_count() {
            let step = self.operation_step_at(slot);
            let key = rows.operation_keys[step];
            if slot != 0 && (key < previous_key || (key == previous_key && step <= previous_step)) {
                invalid_resident_descriptor();
            }
            previous_key = key;
            previous_step = step;
            slot += 1;
        }
    }

    fn operation_range(&self, key: u32) -> core::ops::Range<usize> {
        use crate::global::event_program::row_partition_point;
        let key_at = |slot| self.operation_key_for_step(self.operation_step_at(slot));
        let mut low = 0;
        let mut high = self.local_step_count();
        while low < high {
            let middle = low + (high - low) / 2;
            let observed = key_at(middle);
            if observed == key {
                // The shared search already excluded the outer prefix and
                // suffix. The two bounds continue on either side of this hit.
                let start =
                    low + row_partition_point(middle - low, |offset| key_at(low + offset) < key);
                let right = middle + 1;
                let end = right
                    + row_partition_point(high - right, |offset| key_at(right + offset) <= key);
                return start..end;
            }
            let below = observed < key;
            low = if below { middle + 1 } else { low };
            high = if below { high } else { middle };
        }
        low..low
    }

    /// This narrows immutable message identity only. Every candidate still
    /// undergoes live ownership, branch, dependency and repetition admission.
    pub(crate) fn receive_candidates(
        &self,
        role: u8,
        label: u8,
    ) -> impl Iterator<Item = usize> + '_ {
        let key = (u32::from(role) << 8) | u32::from(label);
        self.operation_range(key)
            .map(|slot| self.operation_step_at(slot))
    }

    /// Outbound rows within the source span, including completed rows.
    /// Live admission separately checks payload, ownership and progress.
    pub(crate) fn outbound_candidates(
        &self,
        role: u8,
        label: u8,
        source: core::ops::Range<usize>,
    ) -> impl ExactSizeIterator<Item = usize> + Clone + '_ {
        use crate::global::event_program::row_partition_point;

        let key = (1 << 16) | (u32::from(role) << 8) | u32::from(label);
        let mut slots = self.operation_range(key);
        if source != (0..usize::MAX) {
            // Equal-key entries follow local row order, which the constructor
            // checks against source order. Co-resident facets can share an effect.
            let origin_at = |slot| {
                self.local_step_effect(self.operation_step_at(slot))
                    .dense_ordinal()
            };
            let first = slots.start;
            slots.start +=
                row_partition_point(slots.len(), |i| origin_at(first + i) < source.start);
            let first = slots.start;
            slots.end =
                first + row_partition_point(slots.len(), |i| origin_at(first + i) < source.end);
        }
        slots.map(|slot| self.operation_step_at(slot))
    }
}
