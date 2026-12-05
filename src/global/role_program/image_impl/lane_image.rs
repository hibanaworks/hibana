#[cfg(all(test, hibana_repo_tests))]
use super::super::{ROLE_IMAGE_LANE_STRIDE, ROLE_IMAGE_U16_STRIDE};
use super::{
    super::{
        BlobPtr, ColumnRange, LaneSetView, PackedLaneRange, PackedLocalEventRow,
        PackedRollScopeRow, PackedRouteArmRow, ROLE_IMAGE_CONFLICT_STRIDE,
        ROLE_IMAGE_DEPENDENCY_STRIDE, ROLE_IMAGE_EVENT_STRIDE, ROLE_IMAGE_LANE_RANGE_STRIDE,
        ROLE_IMAGE_OWNED_RECEIPT_STRIDE, ROLE_IMAGE_ROLL_ENTRY_STRIDE,
        ROLE_IMAGE_ROLL_SCOPE_STRIDE, ROLE_IMAGE_ROUTE_ARM_LANE_STEP_STRIDE,
        ROLE_IMAGE_ROUTE_ARM_STRIDE, ROLE_IMAGE_ROUTE_SCOPE_STRIDE, RoleLaneImage,
        RouteArmLaneStepRow,
    },
    route_arm_row_index,
};
use crate::global::const_dsl::ScopeId;
#[cfg(all(test, hibana_repo_tests))]
use crate::global::typestate::LocalConflict;
use crate::global::typestate::{LocalDependency, PackedEventConflict, PackedLocalDependency};

mod decode;
#[cfg(all(test, hibana_repo_tests))]
mod tests;
#[cfg(any(kani, all(test, hibana_repo_tests)))]
pub(super) use decode::decode_resident_local_step_lane;
pub(super) use decode::{
    decode_resident_roll_scope, decode_resident_route_arm_lane_step, decode_resident_route_scope,
    passive_child_parent_matches,
};

#[cold]
#[inline(never)]
pub(super) const fn invalid_resident_descriptor() -> ! {
    crate::invariant()
}

impl<'a> RoleLaneImage<'a> {
    #[inline(always)]
    pub(crate) const fn new(columns: &'a super::super::RoleImageColumns, blob: BlobPtr) -> Self {
        Self {
            columns,
            bytes: blob.as_slice(),
        }
    }

    #[inline(always)]
    const fn column_offset(&self, column: ColumnRange, row: usize, stride: usize) -> Option<usize> {
        if row >= column.len as usize {
            return None;
        }
        let offset = column.offset as usize + row * stride;
        if offset + stride > self.bytes.len() {
            invalid_resident_descriptor();
        }
        Some(offset)
    }

    #[inline(always)]
    const fn byte_at(&self, offset: usize) -> u8 {
        self.bytes[offset]
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    const fn read_u8(&self, column: ColumnRange, row: usize, stride: usize) -> Option<u8> {
        match self.column_offset(column, row, stride) {
            Some(offset) => Some(self.byte_at(offset)),
            None => None,
        }
    }

    #[inline(always)]
    const fn read_u16_at(&self, offset: usize) -> u16 {
        self.byte_at(offset) as u16 | ((self.byte_at(offset + 1) as u16) << 8)
    }

    #[inline(always)]
    const fn read_u16(&self, column: ColumnRange, row: usize, stride: usize) -> Option<u16> {
        match self.column_offset(column, row, stride) {
            Some(offset) => Some(self.read_u16_at(offset)),
            None => None,
        }
    }

    #[inline(always)]
    const fn read_u32_at(&self, offset: usize) -> u32 {
        self.read_u16_at(offset) as u32 | ((self.read_u16_at(offset + 2) as u32) << 16)
    }

    #[inline(always)]
    const fn read_u32(&self, column: ColumnRange, row: usize, stride: usize) -> Option<u32> {
        match self.column_offset(column, row, stride) {
            Some(offset) => Some(self.read_u32_at(offset)),
            None => None,
        }
    }

    #[inline(always)]
    pub(crate) const fn local_step_event(&self, step_idx: usize) -> Option<PackedLocalEventRow> {
        match self.column_offset(self.columns.events, step_idx, ROLE_IMAGE_EVENT_STRIDE) {
            Some(offset) => Some(PackedLocalEventRow::from_packed_parts(
                self.read_u16_at(offset),
                self.read_u16_at(offset + 2),
                self.read_u16_at(offset + 4),
                self.read_u16_at(offset + 6),
                self.byte_at(offset + 8),
            )),
            None => None,
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    pub(crate) const fn local_step_lane(
        &self,
        step_idx: usize,
        logical_lane_count: usize,
    ) -> Option<u8> {
        match self.read_u8(self.columns.lanes, step_idx, ROLE_IMAGE_LANE_STRIDE) {
            Some(raw) => match decode_resident_local_step_lane(raw, logical_lane_count) {
                Some(lane) => Some(lane),
                None => invalid_resident_descriptor(),
            },
            None => None,
        }
    }

    #[inline]
    pub(super) const fn lane_bit_view(
        &self,
        range: PackedLaneRange,
        word_len: usize,
    ) -> LaneSetView<'static> {
        if range.is_absent_or_zero_len() {
            /* SAFETY: an empty descriptor lane set has no backing bytes; the
            word span is metadata used only to synthesize zero words. */
            unsafe { LaneSetView::from_bytes(core::ptr::null(), 0, word_len) }
        } else {
            if range.end() > self.columns.lane_bits.len as usize {
                invalid_resident_descriptor();
            }
            let offset = self.columns.lane_bits.offset as usize + range.start();
            if offset + range.len() > self.bytes.len() {
                invalid_resident_descriptor();
            }
            /* SAFETY: the column directory bounds above cover the immutable
            static descriptor allocation for the complete returned view. */
            unsafe {
                LaneSetView::from_bytes(self.bytes.as_ptr().add(offset), range.len(), word_len)
            }
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    pub(super) const fn resident_row_count(&self) -> usize {
        if self.columns.resident_boundaries.len == 0 {
            0
        } else {
            self.columns.resident_boundaries.len as usize - 1
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    pub(super) const fn resident_row_min_start(&self, idx: usize) -> Option<u16> {
        if idx >= self.resident_row_count() {
            return None;
        }
        let row = self.resident_row_range(idx);
        Some(row.start() as u16)
    }

    #[inline(always)]
    pub(crate) const fn dependency_for_index(&self, current_idx: usize) -> Option<LocalDependency> {
        let offset =
            match self.column_offset(self.columns.events, current_idx, ROLE_IMAGE_EVENT_STRIDE) {
                Some(offset) => offset,
                None => invalid_resident_descriptor(),
            };
        let row = self.read_u16_at(offset + 2);
        self.dependency_row(row)
    }

    #[inline(always)]
    pub(crate) const fn dependency_row(&self, row: u16) -> Option<LocalDependency> {
        if row == u16::MAX {
            return None;
        }
        let row = row as usize;
        if row >= self.columns.dependencies.len as usize {
            invalid_resident_descriptor();
        } else {
            match self
                .packed_dependency_row(row)
                .to_dependency(self.columns.events.len as usize)
            {
                Some(dependency) => Some(dependency),
                None => invalid_resident_descriptor(),
            }
        }
    }

    #[inline]
    pub(crate) const fn event_conflict_for_index(&self, current_idx: usize) -> PackedEventConflict {
        let offset =
            match self.column_offset(self.columns.events, current_idx, ROLE_IMAGE_EVENT_STRIDE) {
                Some(offset) => offset,
                None => invalid_resident_descriptor(),
            };
        let row = self.read_u16_at(offset + 4);
        if row == u16::MAX {
            return PackedEventConflict::none();
        }
        let row = row as usize;
        if row >= self.columns.conflicts.len as usize {
            invalid_resident_descriptor();
        } else {
            match self.read_u16(self.columns.conflicts, row, ROLE_IMAGE_CONFLICT_STRIDE) {
                Some(raw) => {
                    let conflict = PackedEventConflict::from_raw(raw);
                    if conflict.is_none() {
                        invalid_resident_descriptor();
                    }
                    conflict
                }
                None => invalid_resident_descriptor(),
            }
        }
    }

    #[inline(always)]
    pub(crate) const fn route_scope_conflict_by_slot(&self, slot: usize) -> PackedEventConflict {
        match self.read_u16(
            self.columns.route_scope_conflicts,
            slot,
            ROLE_IMAGE_CONFLICT_STRIDE,
        ) {
            Some(raw) => PackedEventConflict::from_raw(raw),
            None => invalid_resident_descriptor(),
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(crate) const fn route_commit_range_by_slot(&self, slot: usize, arm: u8) -> PackedLaneRange {
        let row = self.certified_route_commit_range_by_slot(slot, arm);
        let Some(scope) = self.route_scope_row(slot) else {
            invalid_resident_descriptor();
        };
        let mut expected = PackedEventConflict::route_arm(scope, arm);
        let start = row.start();
        let mut pos = row.end();
        while pos > start {
            pos -= 1;
            let current = self.route_commit_row_at(pos);
            if !current.same_route_decision(expected) {
                invalid_resident_descriptor();
            }
            let Some(LocalConflict::RouteArm { scope, .. }) = current.to_conflict() else {
                invalid_resident_descriptor();
            };
            let parent = self.route_commit_parent(scope);
            if pos == start {
                if !parent.is_none() {
                    invalid_resident_descriptor();
                }
                return row;
            }
            if parent.is_none() {
                invalid_resident_descriptor();
            }
            expected = parent;
        }
        invalid_resident_descriptor()
    }

    #[inline(always)]
    pub(super) const fn certified_route_commit_range_by_slot(
        &self,
        slot: usize,
        arm: u8,
    ) -> PackedLaneRange {
        let row_idx = route_arm_row_index(slot, arm);
        let row = self.lane_range_row(self.columns.route_commit_ranges, row_idx);
        if row.is_zero_len() || row.end() > self.columns.route_commit_rows.len as usize {
            invalid_resident_descriptor();
        }
        row
    }

    #[inline(always)]
    pub(crate) const fn route_commit_row_at(&self, idx: usize) -> PackedEventConflict {
        match self.read_u16(
            self.columns.route_commit_rows,
            idx,
            ROLE_IMAGE_CONFLICT_STRIDE,
        ) {
            Some(raw) => PackedEventConflict::from_raw(raw),
            None => invalid_resident_descriptor(),
        }
    }

    #[inline(always)]
    pub(crate) const fn roll_scope_row(&self, slot: usize) -> Option<PackedRollScopeRow> {
        match self.column_offset(self.columns.roll_scopes, slot, ROLE_IMAGE_ROLL_SCOPE_STRIDE) {
            Some(offset) => {
                let Some(_) = decode_resident_roll_scope(self.read_u16_at(offset)) else {
                    invalid_resident_descriptor();
                };
                let row = PackedRollScopeRow::from_packed_parts(
                    self.read_u16_at(offset),
                    self.read_u32_at(offset + 2),
                    self.read_u32_at(offset + 6),
                );
                let event_row = row.event_row();
                if event_row.is_zero_len() || event_row.end() > self.columns.events.len as usize {
                    invalid_resident_descriptor();
                }
                Some(row)
            }
            None => None,
        }
    }

    pub(crate) const fn roll_entry_range(&self, slot: usize) -> PackedLaneRange {
        if self.columns.roll_entry_ranges().len == 0 {
            return PackedLaneRange::new(0, 0);
        }
        let Some(offset) = self.column_offset(
            self.columns.roll_entry_ranges(),
            slot,
            ROLE_IMAGE_LANE_RANGE_STRIDE,
        ) else {
            invalid_resident_descriptor();
        };
        let range = PackedLaneRange::from_raw(self.read_u32_at(offset));
        if range.is_empty() || range.end() > self.columns.roll_entry_view_count as usize {
            invalid_resident_descriptor();
        }
        range
    }

    pub(crate) const fn roll_entry_view(&self, index: usize) -> (u8, u16) {
        let Some(offset) = self.column_offset(
            self.columns.roll_entry_views(),
            index,
            ROLE_IMAGE_ROLL_ENTRY_STRIDE,
        ) else {
            invalid_resident_descriptor();
        };
        (self.byte_at(offset), self.read_u16_at(offset + 1))
    }

    pub(crate) const fn roll_entry_receipts(&self, index: usize) -> PackedLaneRange {
        let Some(offset) = self.column_offset(
            self.columns.roll_entry_views(),
            index,
            ROLE_IMAGE_ROLL_ENTRY_STRIDE,
        ) else {
            invalid_resident_descriptor();
        };
        let range = PackedLaneRange::from_raw(self.read_u32_at(offset + 3));
        if range.is_empty() || range.end() > self.columns.owned_receipt_count as usize {
            invalid_resident_descriptor();
        }
        range
    }

    pub(crate) const fn owned_receipt(&self, index: usize) -> (u16, Option<u16>) {
        let Some(offset) = self.column_offset(
            self.columns.owned_receipts(),
            index,
            ROLE_IMAGE_OWNED_RECEIPT_STRIDE,
        ) else {
            invalid_resident_descriptor();
        };
        let witness = self.read_u16_at(offset + 2);
        (
            self.read_u16_at(offset),
            if witness == u16::MAX {
                None
            } else {
                Some(witness)
            },
        )
    }

    #[inline(always)]
    const fn route_scope_row(&self, slot: usize) -> Option<ScopeId> {
        match self.column_offset(
            self.columns.route_scopes,
            slot,
            ROLE_IMAGE_ROUTE_SCOPE_STRIDE,
        ) {
            Some(offset) => match decode_resident_route_scope(self.read_u16_at(offset)) {
                Some(scope) => Some(scope),
                None => invalid_resident_descriptor(),
            },
            None => None,
        }
    }

    #[inline(always)]
    pub(crate) const fn route_scope_by_slot(&self, slot: usize) -> Option<ScopeId> {
        self.route_scope_row(slot)
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(crate) const fn route_scope_slot(&self, scope: ScopeId) -> Option<usize> {
        let mut found = None;
        let mut slot = 0usize;
        while slot < self.columns.route_scopes.len as usize {
            let Some(candidate) = self.route_scope_row(slot) else {
                invalid_resident_descriptor();
            };
            if candidate.same(scope) {
                if found.is_some() {
                    invalid_resident_descriptor();
                }
                found = Some(slot);
            }
            slot += 1;
        }
        found
    }

    #[cfg(all(test, hibana_repo_tests))]
    const fn route_commit_parent(&self, scope: ScopeId) -> PackedEventConflict {
        let Some(slot) = self.route_scope_slot(scope) else {
            invalid_resident_descriptor();
        };
        let parent = self.route_scope_conflict_by_slot(slot);
        match parent.to_conflict() {
            Some(LocalConflict::RouteArm {
                scope: parent_scope,
                ..
            }) if parent_scope.same(scope) => PackedEventConflict::none(),
            Some(_) | None => parent,
        }
    }

    #[inline(always)]
    pub(crate) const fn route_scope_reentry_by_slot(&self, slot: usize) -> bool {
        if self.route_scope_by_slot(slot).is_none() {
            invalid_resident_descriptor();
        }
        self.route_scope_conflict_by_slot(slot).route_reentry()
    }

    #[inline]
    const fn packed_route_arm_row(&self, row_idx: usize) -> PackedRouteArmRow {
        match self.column_offset(
            self.columns.route_arms,
            row_idx,
            ROLE_IMAGE_ROUTE_ARM_STRIDE,
        ) {
            Some(offset) => {
                let row = PackedRouteArmRow::from_packed_parts(
                    self.read_u32_at(offset),
                    self.read_u32_at(offset + 4),
                );
                if row.is_empty() {
                    invalid_resident_descriptor();
                }
                row
            }
            None => invalid_resident_descriptor(),
        }
    }

    #[inline]
    const fn route_arm_row(&self, row_idx: usize) -> PackedRouteArmRow {
        let row = self.packed_route_arm_row(row_idx);
        let event_row = row.event_row();
        let range = self.route_arm_lane_step_range(row_idx);
        if event_row.end() > self.columns.events.len as usize
            || (event_row.is_zero_len() != range.is_zero_len())
        {
            invalid_resident_descriptor();
        }
        row
    }

    #[inline(always)]
    const fn packed_dependency_row(&self, row: usize) -> PackedLocalDependency {
        match self.column_offset(self.columns.dependencies, row, ROLE_IMAGE_DEPENDENCY_STRIDE) {
            Some(offset) => PackedLocalDependency::from_packed_parts(
                self.read_u16_at(offset),
                self.read_u16_at(offset + 2),
                self.read_u16_at(offset + 4),
                self.read_u16_at(offset + 6),
            ),
            None => invalid_resident_descriptor(),
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    pub(crate) const fn passive_arm_child_ordinal_by_slot(
        &self,
        slot: usize,
        arm: u8,
    ) -> Option<u16> {
        let row = self.route_arm_row(route_arm_row_index(slot, arm));
        self.passive_arm_child_ordinal_from_row(slot, arm, row)
    }

    pub(super) const fn certified_passive_arm_child_ordinal_by_slot(
        &self,
        slot: usize,
        arm: u8,
    ) -> Option<u16> {
        let row = self.packed_route_arm_row(route_arm_row_index(slot, arm));
        self.passive_arm_child_ordinal_from_row(slot, arm, row)
    }

    const fn passive_arm_child_ordinal_from_row(
        &self,
        slot: usize,
        arm: u8,
        row: PackedRouteArmRow,
    ) -> Option<u16> {
        let Some(parent_scope) = self.route_scope_by_slot(slot) else {
            invalid_resident_descriptor();
        };
        match row.child_slot() {
            Some(child_slot) => {
                let child_slot = child_slot as usize;
                if child_slot <= slot {
                    invalid_resident_descriptor();
                }
                let Some(scope) = self.route_scope_by_slot(child_slot) else {
                    invalid_resident_descriptor();
                };
                if !passive_child_parent_matches(
                    parent_scope,
                    arm,
                    scope,
                    self.route_scope_conflict_by_slot(child_slot),
                ) {
                    invalid_resident_descriptor();
                }
                Some(scope.local_ordinal())
            }
            None => None,
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    pub(crate) const fn route_arm_event_row_by_slot(
        &self,
        slot: usize,
        arm: u8,
    ) -> PackedLaneRange {
        let row_idx = route_arm_row_index(slot, arm);
        self.route_arm_row(row_idx).event_row()
    }

    #[inline(always)]
    pub(super) const fn certified_route_arm_event_row_by_slot(
        &self,
        slot: usize,
        arm: u8,
    ) -> PackedLaneRange {
        let row_idx = route_arm_row_index(slot, arm);
        // Image construction already certified the event range. Read
        // its word directly without decoding the unrelated child/lane word.
        match self.read_u32(
            self.columns.route_arms,
            row_idx,
            ROLE_IMAGE_ROUTE_ARM_STRIDE,
        ) {
            Some(raw) => PackedLaneRange::from_raw(raw),
            None => invalid_resident_descriptor(),
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    const fn boundary_at(&self, idx: usize) -> u16 {
        match self.read_u16(self.columns.resident_boundaries, idx, ROLE_IMAGE_U16_STRIDE) {
            Some(value) => value,
            None => invalid_resident_descriptor(),
        }
    }

    #[cfg(all(test, hibana_repo_tests))]
    #[inline(always)]
    pub(super) const fn resident_row_range(&self, idx: usize) -> PackedLaneRange {
        if idx >= self.resident_row_count() {
            invalid_resident_descriptor();
        }
        let start = self.boundary_at(idx) as usize;
        let end = self.boundary_at(idx + 1) as usize;
        if start >= end || end > self.columns.lanes.len as usize {
            invalid_resident_descriptor();
        }
        PackedLaneRange::new(start, end - start)
    }

    #[inline(always)]
    const fn lane_range_row(&self, column: ColumnRange, row_idx: usize) -> PackedLaneRange {
        match self.read_u32(column, row_idx, ROLE_IMAGE_LANE_RANGE_STRIDE) {
            Some(raw) => {
                let row = PackedLaneRange::from_raw(raw);
                if !row.is_canonical_optional_range() {
                    invalid_resident_descriptor();
                }
                row
            }
            None => invalid_resident_descriptor(),
        }
    }

    #[inline(always)]
    pub(super) const fn route_scope_arm_lane_set_by_slot(
        &self,
        slot: usize,
        arm: u8,
        lane_word_count: usize,
    ) -> LaneSetView<'static> {
        let row_idx = route_arm_row_index(slot, arm);
        let row = self.lane_range_row(self.columns.route_arm_lane_rows, row_idx);
        self.lane_bit_view(row, lane_word_count)
    }

    #[inline(always)]
    pub(super) const fn route_scope_offer_lane_set_by_slot(
        &self,
        slot: usize,
        lane_word_count: usize,
    ) -> LaneSetView<'static> {
        let row = self.lane_range_row(self.columns.route_offer_lane_rows, slot);
        self.lane_bit_view(row, lane_word_count)
    }

    const fn route_arm_lane_step_row_at(
        &self,
        row: usize,
        logical_lane_count: usize,
        event_row: PackedLaneRange,
    ) -> RouteArmLaneStepRow {
        match self.column_offset(
            self.columns.route_arm_lane_step_rows,
            row,
            ROLE_IMAGE_ROUTE_ARM_LANE_STEP_STRIDE,
        ) {
            Some(offset) => match decode_resident_route_arm_lane_step(
                RouteArmLaneStepRow::from_packed_parts(
                    self.byte_at(offset),
                    self.read_u16_at(offset + 1),
                    self.read_u16_at(offset + 3),
                ),
                logical_lane_count,
                event_row,
            ) {
                Some(row) => row,
                None => invalid_resident_descriptor(),
            },
            None => invalid_resident_descriptor(),
        }
    }

    const fn route_arm_lane_step_row(
        &self,
        slot: usize,
        arm: u8,
        lane: u8,
        logical_lane_count: usize,
    ) -> Option<RouteArmLaneStepRow> {
        let arm_row_idx = route_arm_row_index(slot, arm);
        if lane as usize >= logical_lane_count {
            return None;
        }
        let arm_row = self.route_arm_row(arm_row_idx);
        let range = self.route_arm_lane_step_range(arm_row_idx);
        let event_row = arm_row.event_row();
        if range.end() > self.columns.route_arm_lane_step_rows.len as usize {
            invalid_resident_descriptor();
        }
        let mut pos = range.start();
        let end = range.end();
        while pos < end {
            let row = self.route_arm_lane_step_row_at(pos, logical_lane_count, event_row);
            if row.lane() == lane {
                return Some(row);
            }
            pos += 1;
        }
        None
    }

    const fn route_arm_lane_step_range(&self, row_idx: usize) -> PackedLaneRange {
        let start = if row_idx == 0 {
            0
        } else {
            self.packed_route_arm_row(row_idx - 1).lane_step_end()
        };
        let end = self.packed_route_arm_row(row_idx).lane_step_end();
        if end < start
            || end - start > super::super::LANE_DOMAIN_SIZE
            || end > self.columns.route_arm_lane_step_rows.len as usize
        {
            invalid_resident_descriptor();
        }
        PackedLaneRange::new(start, end - start)
    }

    #[inline(always)]
    pub(super) const fn route_arm_lane_first_step_by_slot(
        &self,
        slot: usize,
        arm: u8,
        lane: u8,
        logical_lane_count: usize,
    ) -> Option<u16> {
        let row = match self.route_arm_lane_step_row(slot, arm, lane, logical_lane_count) {
            Some(row) => row,
            None => return None,
        };
        Some(row.first_step())
    }

    #[inline(always)]
    pub(super) const fn route_arm_lane_last_step_by_slot(
        &self,
        slot: usize,
        arm: u8,
        lane: u8,
        logical_lane_count: usize,
    ) -> Option<u16> {
        let row = match self.route_arm_lane_step_row(slot, arm, lane, logical_lane_count) {
            Some(row) => row,
            None => return None,
        };
        Some(row.last_step())
    }
}
