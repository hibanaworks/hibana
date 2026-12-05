use super::super::OperationIndex;
#[cfg(all(test, hibana_repo_tests))]
use super::LocalRows;
#[cfg(all(test, hibana_repo_tests))]
use crate::global::const_dsl::EffList;
use crate::global::role_program::{
    LANE_DOMAIN_SIZE, PackedLaneRange, lane_byte_count, lane_byte_index,
};

#[cfg(all(test, hibana_repo_tests))]
mod tests;

const LANE_BITMAP_BYTES: usize = lane_byte_count(LANE_DOMAIN_SIZE);

struct LocalLaneAccumulator {
    lane_bits: [u8; LANE_BITMAP_BYTES],
    lane_order: [u8; LANE_DOMAIN_SIZE],
    first_steps: [u16; LANE_DOMAIN_SIZE],
    last_steps: [u16; LANE_DOMAIN_SIZE],
    relation_count: usize,
    lane_bit_len: usize,
}

impl LocalLaneAccumulator {
    const fn new() -> Self {
        Self {
            lane_bits: [0; LANE_BITMAP_BYTES],
            lane_order: [0; LANE_DOMAIN_SIZE],
            first_steps: [0; LANE_DOMAIN_SIZE],
            last_steps: [0; LANE_DOMAIN_SIZE],
            relation_count: 0,
            lane_bit_len: 0,
        }
    }

    const fn record(&mut self, lane: u8, local_step: usize) {
        if local_step > u16::MAX as usize {
            panic!("local lane step overflow");
        }
        let lane = lane as usize;
        let (byte_idx, bit) = lane_byte_index(lane);
        if self.lane_bits[byte_idx] & bit == 0 {
            self.lane_bits[byte_idx] |= bit;
            self.lane_order[self.relation_count] = lane as u8;
            self.first_steps[lane] = local_step as u16;
            self.relation_count += 1;
            let len = byte_idx + 1;
            if len > self.lane_bit_len {
                self.lane_bit_len = len;
            }
        }
        self.last_steps[lane] = local_step as u16;
    }
}

pub(in crate::global::role_program::image_impl) struct LocalLaneFacts {
    lanes: LocalLaneAccumulator,
    local_row: PackedLaneRange,
}

impl LocalLaneFacts {
    pub(in crate::global::role_program::image_impl) const fn from_operations<const E: usize>(
        operations: &OperationIndex<E>,
        local_row: PackedLaneRange,
    ) -> Self {
        let mut lanes = LocalLaneAccumulator::new();
        let mut step = local_row.start();
        while step < local_row.end() {
            lanes.record(operations.row(step).lane, step);
            step += 1;
        }
        Self { lanes, local_row }
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(in crate::global::role_program::image_impl) const fn for_eff_range<const E: usize>(
        eff_list: &EffList<E>,
        rows: LocalRows<'_, E>,
        start_eff: usize,
        end_eff: usize,
    ) -> Self {
        if start_eff > end_eff || end_eff > eff_list.len() {
            crate::invariant();
        }
        let mut lanes = LocalLaneAccumulator::new();
        let local_row = rows.range(eff_list, start_eff, end_eff);
        let mut local_step = local_row.start();
        let mut eff_idx = start_eff;
        while eff_idx < end_eff {
            let atom = eff_list.atom_at(eff_idx);
            let mut side = 0;
            while side < rows.count(eff_list, eff_idx) {
                lanes.record(atom.lane, local_step);
                local_step += 1;
                side += 1;
            }
            eff_idx += 1;
        }
        Self { lanes, local_row }
    }

    #[inline(always)]
    pub(in crate::global::role_program::image_impl) const fn local_row(&self) -> PackedLaneRange {
        self.local_row
    }

    #[inline(always)]
    pub(in crate::global::role_program::image_impl) const fn lane_bit_len(&self) -> usize {
        self.lanes.lane_bit_len
    }

    #[inline(always)]
    pub(in crate::global::role_program::image_impl) const fn lane_bit(
        &self,
        byte_idx: usize,
    ) -> u8 {
        if byte_idx >= self.lanes.lane_bit_len {
            crate::invariant();
        }
        self.lanes.lane_bits[byte_idx]
    }

    #[inline(always)]
    pub(in crate::global::role_program::image_impl) const fn relation_count(&self) -> usize {
        self.lanes.relation_count
    }

    #[inline(always)]
    pub(in crate::global::role_program::image_impl) const fn relation(
        &self,
        index: usize,
    ) -> (u8, usize, usize) {
        if index >= self.lanes.relation_count {
            crate::invariant();
        }
        let lane = self.lanes.lane_order[index];
        (
            lane,
            self.lanes.first_steps[lane as usize] as usize,
            self.lanes.last_steps[lane as usize] as usize,
        )
    }
}

#[cfg(kani)]
mod kani;
