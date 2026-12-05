use super::super::{
    ColumnRange, PackedLaneRange, PackedLocalEventRow, PackedRollScopeRow,
    ROLE_IMAGE_CONFLICT_STRIDE, ROLE_IMAGE_DEPENDENCY_STRIDE, ROLE_IMAGE_EVENT_STRIDE,
    ROLE_IMAGE_LANE_RANGE_STRIDE, ROLE_IMAGE_LANE_STRIDE, ROLE_IMAGE_OWNED_RECEIPT_STRIDE,
    ROLE_IMAGE_ROLL_ENTRY_STRIDE, ROLE_IMAGE_ROLL_SCOPE_STRIDE,
    ROLE_IMAGE_ROUTE_ARM_LANE_STEP_STRIDE, ROLE_IMAGE_ROUTE_ARM_STRIDE,
    ROLE_IMAGE_ROUTE_SCOPE_STRIDE, ROLE_IMAGE_U16_STRIDE, RoleImageBuild, RoleImageBytes,
    RoleImageColumns, RoleImagePlan, RoleImageRef, RouteArmLaneStepRow, RuntimeRoleFacts,
    ScopeKind,
};
use super::{projection, route_arm_row_index};
use crate::global::compiled::images::CompiledProgramRef;
use crate::global::const_dsl::EffList;
use crate::global::typestate::{PackedEventConflict, PackedLocalDependency};

mod lanes;
mod layout;
mod receipts;
mod route_index;
pub(super) mod route_topology;
use layout::validate_role_image_layout;

impl RoleImagePlan {
    pub(crate) const fn build_if_fits<const N: usize, const E: usize>(
        &self,
        source: (&EffList<E>, &projection::ScopeFacts<E>),
        facts: RuntimeRoleFacts,
        rows: (projection::LocalRows<'_, E>, &super::OperationIndex<E>),
    ) -> Option<RoleImageBuild<N>> {
        if self.blob_len() > N {
            return None;
        }
        Some(RoleImageBytes::<N>::emit(source, facts, rows, self.columns))
    }
}

impl<const N: usize> RoleImageBuild<N> {
    #[inline(always)]
    pub(crate) const fn image_ref(
        &'static self,
        program: &'static CompiledProgramRef,
        role: u8,
        facts: RuntimeRoleFacts,
    ) -> RoleImageRef {
        self.bytes.image_ref(program, role, facts, &self.columns)
    }
}

impl<const N: usize> RoleImageBytes<N> {
    #[inline(always)]
    const fn empty() -> Self {
        Self { bytes: [0; N] }
    }

    #[inline(always)]
    pub(crate) const fn image_ref(
        &'static self,
        program: &'static CompiledProgramRef,
        role: u8,
        facts: RuntimeRoleFacts,
        columns: &'static RoleImageColumns,
    ) -> RoleImageRef {
        RoleImageRef::new(program, role, facts, columns, &self.bytes)
    }

    #[inline(always)]
    const fn write_u8(&mut self, offset: usize, value: u8) {
        self.bytes[offset] = value;
    }

    #[inline(always)]
    const fn write_u16(&mut self, offset: usize, value: u16) {
        let bytes = value.to_le_bytes();
        self.bytes[offset] = bytes[0];
        self.bytes[offset + 1] = bytes[1];
    }

    #[inline(always)]
    const fn write_u32(&mut self, offset: usize, value: u32) {
        let bytes = value.to_le_bytes();
        self.bytes[offset] = bytes[0];
        self.bytes[offset + 1] = bytes[1];
        self.bytes[offset + 2] = bytes[2];
        self.bytes[offset + 3] = bytes[3];
    }

    #[inline(always)]
    const fn column_offset(column: ColumnRange, row: usize, stride: usize) -> usize {
        if row >= column.len as usize {
            panic!("role image");
        }
        column.offset as usize + row * stride
    }

    #[inline(always)]
    const fn w8(&mut self, column: ColumnRange, row: usize, stride: usize, value: u8) {
        self.write_u8(Self::column_offset(column, row, stride), value);
    }

    #[inline(always)]
    const fn w16(&mut self, column: ColumnRange, row: usize, stride: usize, value: u16) {
        self.write_u16(Self::column_offset(column, row, stride), value);
    }

    #[inline(always)]
    const fn w32(&mut self, column: ColumnRange, row: usize, stride: usize, value: u32) {
        self.write_u32(Self::column_offset(column, row, stride), value);
    }

    #[inline(always)]
    const fn write_event(&mut self, column: ColumnRange, row: usize, event: PackedLocalEventRow) {
        let offset = Self::column_offset(column, row, ROLE_IMAGE_EVENT_STRIDE);
        self.write_u16(offset, event.eff_index);
        self.write_u16(offset + 2, event.dependency_row);
        self.write_u16(offset + 4, event.conflict_row);
        self.write_u16(offset + 6, event.scope().raw());
        self.write_u8(offset + 8, event.flags);
    }

    #[inline(always)]
    const fn write_route_arm_lane_step(
        &mut self,
        column: ColumnRange,
        row: usize,
        step: RouteArmLaneStepRow,
    ) {
        let offset = Self::column_offset(column, row, ROLE_IMAGE_ROUTE_ARM_LANE_STEP_STRIDE);
        self.write_u8(offset, step.lane());
        self.write_u16(offset + 1, step.first_step());
        self.write_u16(offset + 3, step.last_step());
    }

    #[inline(always)]
    const fn write_dependency_row(
        &mut self,
        column: ColumnRange,
        row: usize,
        dependency: PackedLocalDependency,
    ) {
        let offset = Self::column_offset(column, row, ROLE_IMAGE_DEPENDENCY_STRIDE);
        self.write_u16(offset, dependency.start());
        self.write_u16(offset + 2, dependency.end());
        self.write_u16(offset + 4, dependency.dep_scope());
        self.write_u16(offset + 6, dependency.conflict_route());
    }

    #[inline(always)]
    const fn write_route_arm_row(
        &mut self,
        column: ColumnRange,
        row: usize,
        arm_row: super::super::PackedRouteArmRow,
    ) {
        let offset = Self::column_offset(column, row, ROLE_IMAGE_ROUTE_ARM_STRIDE);
        self.write_u32(offset, arm_row.event_row_raw());
        self.write_u32(offset + 4, arm_row.lane_step_end_and_child_slot_raw());
    }

    #[inline(always)]
    const fn write_roll_scope_row(
        &mut self,
        column: ColumnRange,
        row: usize,
        roll_row: PackedRollScopeRow,
    ) {
        let offset = Self::column_offset(column, row, ROLE_IMAGE_ROLL_SCOPE_STRIDE);
        self.write_u16(offset, roll_row.scope_raw());
        self.write_u32(offset + 2, roll_row.event_row_raw());
        self.write_u32(offset + 6, roll_row.retirement_raw());
    }

    pub(crate) const fn emit<const E: usize>(
        source: (&EffList<E>, &projection::ScopeFacts<E>),
        facts: RuntimeRoleFacts,
        rows: (projection::LocalRows<'_, E>, &super::OperationIndex<E>),
        columns: RoleImageColumns,
    ) -> RoleImageBuild<N> {
        let (eff_list, scopes) = source;
        let (rows, operations) = rows;
        let footprint = facts.footprint();
        let local_len = footprint.local_step_count;
        let route_scope_len = footprint.route_scope_count;
        let route_arm_len = route_scope_len * 2;
        validate_role_image_layout::<N>(columns, facts);

        let mut out = Self::empty();
        let markers = eff_list.scope_markers();
        let mut dependency_row = 0usize;
        let mut conflict_row = 0usize;
        let mut local_step = 0usize;
        while local_step < operations.len() {
            let projected = operations.row(local_step);
            if projected.lane as usize >= footprint.logical_lane_count {
                panic!("local event lane outside role logical domain");
            }
            let mut event = projected.event;
            if !projected.dependency.is_none() {
                out.write_dependency_row(
                    columns.dependencies,
                    dependency_row,
                    projected.dependency,
                );
                event = event.with_dependency_row(dependency_row);
                dependency_row += 1;
            }
            if !projected.conflict.is_none() {
                out.w16(
                    columns.conflicts,
                    conflict_row,
                    ROLE_IMAGE_CONFLICT_STRIDE,
                    projected.conflict.raw(),
                );
                event = event.with_conflict_row(conflict_row);
                conflict_row += 1;
            }
            out.write_event(columns.events, local_step, event);
            out.w8(
                columns.lanes,
                local_step,
                ROLE_IMAGE_LANE_STRIDE,
                projected.lane,
            );
            local_step += 1;
        }
        if local_step != local_len
            || dependency_row != columns.dependencies.len as usize
            || conflict_row != columns.conflicts.len as usize
        {
            panic!("role image plan mismatch");
        }

        let active_lane_facts = projection::LocalLaneFacts::from_operations(
            operations,
            rows.range(eff_list, 0, eff_list.len()),
        );
        let active_lane_row = out.write_lane_bit_row(columns.lane_bits, 0, &active_lane_facts);
        let mut lane_bit_row = active_lane_row.end();

        let resident_row_count = if columns.resident_boundaries.len == 0 {
            0
        } else {
            columns.resident_boundaries.len as usize - 1
        };
        let mut resident_rows = projection::ResidentRowCursor::new(eff_list, rows);
        let mut resident_row = 0usize;
        let mut resident_end = None;
        while let Some(row) = resident_rows.next() {
            if resident_row >= resident_row_count {
                panic!("role image plan mismatch");
            }
            if resident_row == 0 {
                out.w16(
                    columns.resident_boundaries,
                    0,
                    ROLE_IMAGE_U16_STRIDE,
                    row.start() as u16,
                );
            } else {
                let Some(previous_end) = resident_end else {
                    panic!("role resident row boundary missing");
                };
                if previous_end != row.start() {
                    panic!("role resident rows must be contiguous");
                }
            }
            out.w16(
                columns.resident_boundaries,
                resident_row + 1,
                ROLE_IMAGE_U16_STRIDE,
                row.end() as u16,
            );
            resident_end = Some(row.end());
            resident_row += 1;
        }

        let retained = operations.retained();
        let mut retained_slots = [None; crate::global::const_dsl::ScopeId::LOCAL_CAPACITY as usize];
        let mut retained_count = 0usize;
        let mut index = 0usize;
        while index < markers.len() {
            let marker = markers.at(index);
            if markers.is_first_enter(index)
                && matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
                && retained[marker.scope_id.local_ordinal() as usize]
            {
                retained_slots[marker.scope_id.local_ordinal() as usize] = Some(retained_count);
                retained_count += 1;
            }
            index += 1;
        }
        let mut route_slot = 0usize;
        let mut route_arm_lane_step_row = 0usize;
        let mut route_commit_row = 0usize;
        let mut marker_idx = 0usize;
        while marker_idx < markers.len() {
            let marker = markers.at(marker_idx);
            if markers.is_first_enter(marker_idx)
                && matches!(marker.scope_id.kind(), Some(ScopeKind::Route))
                && retained[marker.scope_id.local_ordinal() as usize]
            {
                let scope = marker.scope_id;
                out.w16(
                    columns.route_scopes,
                    route_slot,
                    ROLE_IMAGE_ROUTE_SCOPE_STRIDE,
                    scope.raw(),
                );
                let scope_conflict = PackedEventConflict::from_conflict(scopes.conflict(scope))
                    .with_route_reentry(marker.reentry);
                out.w16(
                    columns.route_scope_conflicts,
                    route_slot,
                    ROLE_IMAGE_CONFLICT_STRIDE,
                    scope_conflict.raw(),
                );
                let Some(ranges) =
                    crate::global::const_dsl::closed_route_arm_ranges_from_first_enter(
                        markers, marker_idx,
                    )
                else {
                    panic!("route scope missing binary arm ranges");
                };
                let commit_len = projection::route_commit_row_count(scopes, scope);
                let mut local_rows = [PackedLaneRange::EMPTY; 2];
                let mut arm_lane_rows = [PackedLaneRange::EMPTY; 2];
                let mut arm = 0usize;
                while arm < 2 {
                    let (start_eff, end_eff) = ranges[arm];
                    let lane_facts = projection::LocalLaneFacts::from_operations(
                        operations,
                        rows.range(eff_list, start_eff, end_eff),
                    );
                    let local_row = lane_facts.local_row();
                    local_rows[arm] = local_row;
                    let arm_row_index = route_arm_row_index(route_slot, arm as u8);
                    let lane_row =
                        out.write_lane_bit_row(columns.lane_bits, lane_bit_row, &lane_facts);
                    arm_lane_rows[arm] = lane_row;
                    lane_bit_row += lane_row.len();
                    out.w32(
                        columns.route_arm_lane_rows,
                        arm_row_index,
                        ROLE_IMAGE_LANE_RANGE_STRIDE,
                        lane_row.raw(),
                    );
                    let written_steps = out.write_route_arm_lane_steps(
                        columns.route_arm_lane_step_rows,
                        route_arm_lane_step_row,
                        &lane_facts,
                    );
                    let lane_step_row =
                        PackedLaneRange::new(route_arm_lane_step_row, written_steps);
                    route_arm_lane_step_row += written_steps;
                    let child_slot =
                        match projection::passive_route_child_enter(markers, marker_idx, arm as u8)
                        {
                            Some(child) => {
                                let child_scope = markers.at(child).scope_id;
                                let Some(child_slot) =
                                    retained_slots[child_scope.local_ordinal() as usize]
                                else {
                                    panic!("passive route child scope missing route row slot");
                                };
                                if child_slot <= route_slot {
                                    panic!(
                                        "passive route child scope must follow parent route slot"
                                    );
                                }
                                Some(child_slot)
                            }
                            None => None,
                        };
                    out.write_route_arm_row(
                        columns.route_arms,
                        arm_row_index,
                        super::super::PackedRouteArmRow::new(local_row, child_slot, lane_step_row),
                    );
                    let commit_range = PackedLaneRange::new(route_commit_row, commit_len);
                    out.w32(
                        columns.route_commit_ranges,
                        arm_row_index,
                        ROLE_IMAGE_LANE_RANGE_STRIDE,
                        commit_range.raw(),
                    );
                    let mut commits = projection::RouteCommitCursor::new(scopes, scope, arm as u8);
                    let mut pos = commit_len;
                    while let Some(conflict) = commits.next() {
                        if pos == 0 {
                            panic!("route commit rows exceed planned length");
                        }
                        pos -= 1;
                        out.w16(
                            columns.route_commit_rows,
                            route_commit_row + pos,
                            ROLE_IMAGE_CONFLICT_STRIDE,
                            conflict.raw(),
                        );
                    }
                    if pos != 0 {
                        panic!("route commit rows do not fill planned length");
                    }
                    route_commit_row += commit_len;
                    arm += 1;
                }
                let offer_row = out.write_lane_bit_union_row(
                    columns.lane_bits,
                    lane_bit_row,
                    arm_lane_rows[0],
                    arm_lane_rows[1],
                );
                lane_bit_row += offer_row.len();
                out.w32(
                    columns.route_offer_lane_rows,
                    route_slot,
                    ROLE_IMAGE_LANE_RANGE_STRIDE,
                    offer_row.raw(),
                );
                route_slot += 1;
            }
            marker_idx += 1;
        }

        let mut roll_scope = 0usize;
        let mut roll_entry = 0usize;
        let receipt_ranges = out.write_owned_receipts(eff_list, rows, columns);
        marker_idx = 0;
        while marker_idx < markers.len() {
            let marker = markers.at(marker_idx);
            if markers.is_first_enter(marker_idx)
                && matches!(marker.scope_id.kind(), Some(ScopeKind::Roll))
            {
                let end_eff =
                    projection::scope_segment_end(markers, marker_idx, Some(eff_list.len()));
                let row = projection::local_step_range_for_eff_range(
                    eff_list,
                    marker.offset(),
                    end_eff,
                    rows,
                );
                if !row.is_absent_or_zero_len() {
                    let first_entry = roll_entry;
                    let bounds = (marker.offset(), end_eff);
                    let entries = rows.roll_entry_uses(eff_list, bounds.0, bounds.1);
                    if columns.roll_entry_view_count != 0 {
                        let mut role = 0usize;
                        while role < entries.len() {
                            if let Some(entry) = entries[role]
                                && entry.local
                            {
                                let offset = Self::column_offset(
                                    columns.roll_entry_views(),
                                    roll_entry,
                                    ROLE_IMAGE_ROLL_ENTRY_STRIDE,
                                );
                                out.write_u8(offset, role as u8);
                                out.write_u16(offset + 1, rows.roll_entry_binding(entry));
                                out.write_u32(offset + 3, receipt_ranges[role].raw());
                                roll_entry += 1;
                            }
                            role += 1;
                        }
                    }
                    if columns.roll_entry_ranges().len != 0 {
                        out.w32(
                            columns.roll_entry_ranges(),
                            roll_scope,
                            ROLE_IMAGE_LANE_RANGE_STRIDE,
                            PackedLaneRange::new(first_entry, roll_entry - first_entry).raw(),
                        );
                    }
                    let mut packed = PackedRollScopeRow::new(marker.scope_id, row);
                    if let Some((transfer, witness)) =
                        rows.roll_retirement(eff_list, (marker.scope_id, bounds), &entries)
                    {
                        packed = packed.with_retirement(transfer, witness);
                    }
                    out.write_roll_scope_row(columns.roll_scopes, roll_scope, packed);
                    roll_scope += 1;
                }
            }
            marker_idx += 1;
        }

        let mut masks = super::parallel_masks::MaskRows::new();
        while let Some(row) = masks.next(eff_list, (rows, operations)) {
            let mut byte = 0;
            while byte < row.len() {
                out.w8(
                    columns.lane_bits,
                    lane_bit_row,
                    ROLE_IMAGE_LANE_STRIDE,
                    row.byte(byte),
                );
                lane_bit_row += 1;
                byte += 1;
            }
        }

        if route_slot != route_scope_len
            || route_slot * 2 != route_arm_len
            || resident_row != resident_row_count
            || lane_bit_row != columns.lane_bits.len as usize
            || route_arm_lane_step_row != columns.route_arm_lane_step_rows.len as usize
            || route_commit_row != columns.route_commit_rows.len as usize
            || roll_scope != columns.roll_scopes.len as usize
            || roll_entry != columns.roll_entry_view_count as usize
        {
            panic!("role image plan mismatch");
        }

        if operations.len() != local_len {
            panic!("operation index does not cover local rows");
        }
        let operation_index = columns.operation_index();
        let mut slot = 0;
        while slot < operations.len() {
            out.w16(
                operation_index,
                slot,
                ROLE_IMAGE_U16_STRIDE,
                operations.at(slot) as u16,
            );
            slot += 1;
        }
        out.write_route_index(columns);
        out.write_route_topology(source, operations, columns);
        let offset = columns.blob_len();
        if offset > super::super::ROLE_IMAGE_STORAGE_BYTE_CAPACITY {
            panic!("role image");
        }
        if offset > out.bytes.len() {
            panic!("role image");
        }
        RoleImageBuild {
            bytes: out,
            columns,
        }
    }
}

#[cfg(all(test, hibana_repo_tests))]
#[path = "tests/conflict_reuse.rs"]
mod conflict_reuse;
