use super::super::super::{
    ColumnRange, PackedLaneRange, ROLE_IMAGE_LANE_STRIDE, RoleImageBytes, RouteArmLaneStepRow,
};
use super::super::projection::LocalLaneFacts;

impl<const N: usize> RoleImageBytes<N> {
    const fn zero_extended_lane_bit_from_row(
        &self,
        column: ColumnRange,
        row: PackedLaneRange,
        index: usize,
    ) -> u8 {
        if index >= row.len() {
            return 0;
        }
        let source_row = row.start() + index;
        if source_row >= column.len as usize {
            crate::invariant();
        }
        self.bytes[Self::column_offset(column, source_row, ROLE_IMAGE_LANE_STRIDE)]
    }

    pub(super) const fn write_lane_bit_row(
        &mut self,
        column: ColumnRange,
        row_start: usize,
        facts: &LocalLaneFacts,
    ) -> PackedLaneRange {
        let len = facts.lane_bit_len();
        if len == 0 {
            return PackedLaneRange::new(0, 0);
        }
        let mut idx = 0usize;
        while idx < len {
            self.w8(
                column,
                row_start + idx,
                ROLE_IMAGE_LANE_STRIDE,
                facts.lane_bit(idx),
            );
            idx += 1;
        }
        PackedLaneRange::new(row_start, len)
    }

    pub(super) const fn write_lane_bit_union_row(
        &mut self,
        column: ColumnRange,
        row_start: usize,
        left: PackedLaneRange,
        right: PackedLaneRange,
    ) -> PackedLaneRange {
        let left_len = left.len();
        let right_len = right.len();
        let len = if left_len > right_len {
            left_len
        } else {
            right_len
        };
        if len == 0 {
            return PackedLaneRange::new(0, 0);
        }
        if row_start < left.end() || row_start < right.end() {
            crate::invariant();
        }
        let mut idx = 0usize;
        while idx < len {
            let left_bits = self.zero_extended_lane_bit_from_row(column, left, idx);
            let right_bits = self.zero_extended_lane_bit_from_row(column, right, idx);
            self.w8(
                column,
                row_start + idx,
                ROLE_IMAGE_LANE_STRIDE,
                left_bits | right_bits,
            );
            idx += 1;
        }
        PackedLaneRange::new(row_start, len)
    }

    pub(super) const fn write_route_arm_lane_steps(
        &mut self,
        column: ColumnRange,
        row_start: usize,
        facts: &LocalLaneFacts,
    ) -> usize {
        let mut written = 0;
        while written < facts.relation_count() {
            let (lane, first, last) = facts.relation(written);
            self.write_route_arm_lane_step(
                column,
                row_start + written,
                RouteArmLaneStepRow::new(lane, first, last),
            );
            written += 1;
        }
        written
    }
}
